// background.js — RIDE Universal Browser Extension
//
// Hands links off to the desktop app via the "idr://" custom protocol, which the
// desktop app registers with the OS itself (Windows, macOS, Linux).
// Opening idr://<percent-encoded-url> in a background tab makes the OS launch (or
// forward to an already-running) RIDE with that URL, exactly like
// clicking a magnet: or mailto: link — no native-messaging host install required.
// Note: on macOS this extension must be packaged as a Safari Web Extension (via
// Xcode's safari-web-extension-converter) for the idr:// handoff to reach a macOS
// build of RIDE; this file targets the shared WebExtension API surface.
//
// It also watches network responses for audio/video files and streaming playlists,
// keeps a per-tab list (shown in the popup and by the on-video download button in
// content.js), and badges the toolbar icon with the count.

// ---- media detection --------------------------------------------------------------

const MEDIA_EXT = /\.(mp4|m4v|webm|mkv|mov|avi|wmv|flv|3gp|ogv|mp3|m4a|aac|ogg|oga|opus|wav|flac|wma|m3u8|mpd)(?:$|[?#])/i;
const SEGMENT_EXT = /\.(ts|m4s|aac\.part|cmfv|cmfa)(?:$|[?#])/i;
const MIN_FILE_BYTES = 256 * 1024; // smaller responses are usually previews, ads or fragments
const MAX_ITEMS_PER_TAB = 60;

function headerValue(headers, name) {
  const h = (headers || []).find((x) => x.name.toLowerCase() === name);
  return h ? h.value : "";
}

// Classifies a response as a downloadable file, a streaming playlist, or nothing.
function classifyMedia(url, mime) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    return null;
  }
  if (!["http:", "https:"].includes(parsed.protocol)) return null;
  const path = parsed.pathname;
  const type = (mime || "").split(";")[0].trim().toLowerCase();

  if (type === "application/vnd.apple.mpegurl" || type === "application/x-mpegurl" || /\.m3u8$/i.test(path)) {
    return { kind: "hls", type: "HLS stream" };
  }
  if (type === "application/dash+xml" || /\.mpd$/i.test(path)) {
    return { kind: "dash", type: "DASH stream" };
  }
  // Pieces of adaptive streams are useless on their own.
  if (SEGMENT_EXT.test(path) || type === "video/mp2t" || type === "video/iso.segment") return null;
  // Players that fetch byte ranges via query parameters are streaming fragments.
  if (/[?&](range|bytestart|byteend)=/i.test(parsed.search)) return null;

  const isMediaType = type.startsWith("video/") || type.startsWith("audio/");
  if (!isMediaType && !MEDIA_EXT.test(path)) return null;
  const ext = (path.match(/\.([a-z0-9]{2,5})$/i) || [])[1];
  const label = ext ? ext.toUpperCase() : (type.split("/")[1] || "media").toUpperCase();
  return { kind: type.startsWith("audio/") || /^(mp3|m4a|aac|ogg|oga|opus|wav|flac|wma)$/i.test(ext || "") ? "audio" : "video", type: label };
}

// Pages the desktop app can read itself (through yt-dlp). These players stream in pieces,
// so the page's own address is what has to be sent, not anything the network showed.
const VIDEO_PAGES = [
  [/(^|\.)youtube(-nocookie)?\.com$/, /^\/(watch$|(shorts|live|embed)\/.)/],
  [/^youtu\.be$/, /^\/./],
  [/(^|\.)vimeo\.com$/, /\/\d+/],
  [/(^|\.)dailymotion\.com$/, /^\/video\/./],
  [/(^|\.)twitch\.tv$/, /\/(videos|clip)\/./],
  [/(^|\.)tiktok\.com$/, /\/video\/./],
  [/(^|\.)instagram\.com$/, /\/(p|reel|tv)\/./],
  [/(^|\.)(x|twitter)\.com$/, /\/status\/\d/],
  [/(^|\.)facebook\.com$/, /^\/watch|\/(videos|reel)\/./],
  [/^fb\.watch$/, /^\/./],
  [/(^|\.)reddit\.com$/, /\/comments\/./],
  [/(^|\.)bilibili\.com$/, /^\/video\/./],
  [/(^|\.)rumble\.com$/, /^\/v[a-z0-9]+-/],
  [/(^|\.)streamable\.com$/, /^\/[a-z0-9]+$/]
];

function isVideoPage(url) {
  try {
    const u = new URL(url);
    return /^https?:$/.test(u.protocol) && VIDEO_PAGES.some(([host, path]) => host.test(u.hostname) && path.test(u.pathname));
  } catch {
    return false;
  }
}

// Total size from Content-Range ("bytes 0-99/12345") or Content-Length.
function responseSize(headers, statusCode) {
  const range = headerValue(headers, "content-range");
  const m = /\/(\d+)\s*$/.exec(range);
  if (m) return Number(m[1]);
  const len = Number(headerValue(headers, "content-length"));
  return statusCode === 200 && Number.isFinite(len) ? len : 0;
}

function nameFromUrl(url) {
  try {
    const last = decodeURIComponent(new URL(url).pathname.split("/").filter(Boolean).pop() || "");
    return last || new URL(url).hostname;
  } catch {
    return url;
  }
}

// The list lives in storage.session so it survives the service worker being suspended.
function tabKey(tabId) {
  return `media_${tabId}`;
}

function getTabMedia(tabId) {
  return new Promise((resolve) => {
    chrome.storage.session.get({ [tabKey(tabId)]: [] }, (data) => {
      resolve(chrome.runtime.lastError ? [] : data[tabKey(tabId)]);
    });
  });
}

function setTabMedia(tabId, items) {
  chrome.storage.session.set({ [tabKey(tabId)]: items }, () => void chrome.runtime.lastError);
  const n = items.length;
  chrome.action.setBadgeText({ tabId, text: n ? String(n) : "" }, () => void chrome.runtime.lastError);
  if (n) chrome.action.setBadgeBackgroundColor({ tabId, color: "#16a34a" }, () => void chrome.runtime.lastError);
}

// storage.session writes are async, so serialize updates per tab to avoid lost items.
const tabLocks = new Map();
function updateTabMedia(tabId, fn) {
  const prev = tabLocks.get(tabId) || Promise.resolve();
  const next = prev.then(async () => {
    const items = await getTabMedia(tabId);
    const out = fn(items);
    if (out) setTabMedia(tabId, out);
  });
  tabLocks.set(tabId, next.catch(() => {}));
  return next;
}

chrome.webRequest.onHeadersReceived.addListener(
  (details) => {
    if (details.tabId < 0 || details.statusCode < 200 || details.statusCode >= 300) return;
    const mime = headerValue(details.responseHeaders, "content-type");
    const media = classifyMedia(details.url, mime);
    if (!media) return;
    const size = responseSize(details.responseHeaders, details.statusCode);
    if ((media.kind === "video" || media.kind === "audio") && size > 0 && size < MIN_FILE_BYTES) return;

    updateTabMedia(details.tabId, (items) => {
      const existing = items.find((i) => i.url === details.url);
      if (existing) {
        if (size > existing.size) {
          existing.size = size;
          return items;
        }
        return null;
      }
      items.push({
        url: details.url,
        name: nameFromUrl(details.url),
        kind: media.kind,
        type: media.type,
        size,
        frame: details.frameId === 0 ? "page" : "frame",
        seenAt: Date.now(),
      });
      return items.slice(-MAX_ITEMS_PER_TAB);
    });
  },
  { urls: ["<all_urls>"], types: ["media", "xmlhttprequest", "other", "object", "sub_frame"] },
  ["responseHeaders"]
);

// A new page in the tab starts a fresh list.
chrome.tabs.onUpdated.addListener((tabId, changeInfo) => {
  if (changeInfo.status === "loading" && changeInfo.url) {
    updateTabMedia(tabId, () => []);
  }
});

chrome.tabs.onRemoved.addListener((tabId) => {
  chrome.storage.session.remove(tabKey(tabId), () => void chrome.runtime.lastError);
  tabLocks.delete(tabId);
});

// Best single pick for "download this video": the largest direct file, video before audio.
function bestMedia(items) {
  const files = items.filter((i) => i.kind === "video" || i.kind === "audio");
  files.sort((a, b) => (a.kind === b.kind ? b.size - a.size : a.kind === "video" ? -1 : 1));
  return files[0] || null;
}

// ---- context menus ----------------------------------------------------------------

chrome.runtime.onInstalled.addListener(() => {
  chrome.storage.local.get({ videoButton: null }, (s) => {
    if (s.videoButton === null) chrome.storage.local.set({ videoButton: true });
  });

  chrome.contextMenus.create({
    id: "idr_download_link",
    title: "Download with RIDE",
    contexts: ["link", "image", "video", "audio"]
  });

  chrome.contextMenus.create({
    id: "idr_download_torrent",
    title: "Download Torrent / Magnet with RIDE",
    contexts: ["link"]
  });

  chrome.contextMenus.create({
    id: "idr_download_page",
    title: "Download All Media on Page",
    contexts: ["page"]
  });
});

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const page = (tab && tab.url) || info.pageUrl || "";
  if (info.menuItemId === "idr_download_page") {
    await sendPageMedia(tab, page);
    return;
  }
  const player = info.mediaType === "video" || info.mediaType === "audio";
  if (player && !info.linkUrl) {
    // An embedded player's own frame comes first, then the page around it.
    const videoPage = [info.frameUrl, page].find(isVideoPage);
    if (videoPage) {
      sendDownloadToApp(videoPage);
      return;
    }
  }
  let targetUrl = info.linkUrl || info.srcUrl || info.pageUrl;
  // Players that stream through MediaSource expose a blob: URL; use what the network saw instead.
  if (player && targetUrl && !/^https?:/i.test(targetUrl) && tab) {
    const pick = bestMedia(await getTabMedia(tab.id));
    if (!pick) {
      showNotification("No downloadable file found", "This player streams in pieces or uses protection, so there's no single file to send.");
      return;
    }
    targetUrl = pick.url;
  }
  if (targetUrl) {
    sendDownloadToApp(targetUrl, () => {}, page);
  }
});

// "Download All Media on Page": the page itself on video sites, else every file this tab
// loaded, else its first streaming playlist (later ones are usually other qualities of it).
async function sendPageMedia(tab, page) {
  if (isVideoPage(page)) {
    sendDownloadToApp(page);
    return;
  }
  const items = tab ? await getTabMedia(tab.id) : [];
  const files = items.filter((i) => i.kind === "video" || i.kind === "audio");
  const wanted = files.length ? files : items.slice(0, 1);
  if (!wanted.length) {
    showNotification("No media found on this page", "Start playing the video or audio, then try again.");
    return;
  }
  for (const item of wanted) sendDownloadToApp(item.url, () => {}, page);
}

// ---- download capture -------------------------------------------------------------

const DEFAULT_CAPTURE_TYPES =
  "zip rar 7z tar gz bz2 xz iso img exe msi dmg pkg apk deb rpm appimage " +
  "mp4 mkv avi mov wmv webm flv m4v mp3 m4a flac wav ogg aac opus pdf epub torrent";

// Keys held on the last link click (from content.js); valid for a few seconds.
async function recentClickKeys() {
  const { idrClickKeys } = await chrome.storage.session.get({ idrClickKeys: null });
  if (!idrClickKeys || Date.now() - idrClickKeys.at > 4000) return { alt: false, shift: false };
  chrome.storage.session.remove("idrClickKeys", () => void chrome.runtime.lastError);
  return idrClickKeys;
}

function fileExtension(item) {
  const name = (item.filename || "").split(/[\\/]/).pop() || nameFromUrl(item.finalUrl || item.url) || "";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

// "*" matches any run of characters; everything else must match exactly.
function wildcardMatch(pattern, text) {
  const parts = pattern.split("*");
  if (parts.length === 1) return pattern === text;
  if (!text.startsWith(parts[0])) return false;
  let pos = parts[0].length;
  for (let i = 1; i < parts.length - 1; i++) {
    const at = text.indexOf(parts[i], pos);
    if (at < 0) return false;
    pos = at + parts[i].length;
  }
  const last = parts[parts.length - 1];
  return text.length - pos >= last.length && text.endsWith(last);
}

// "*.example.com" style patterns, separated by spaces, commas or new lines. A plain
// "example.com" also covers its subdomains.
function siteMatches(host, patterns) {
  return patterns
    .toLowerCase()
    .split(/[\s,]+/)
    .filter(Boolean)
    .some((p) => wildcardMatch(p, host) || (!p.includes("*") && host.endsWith("." + p)));
}

// Intercept browser downloads (including .torrent, .zip, .exe, etc.) if enabled
chrome.downloads.onCreated.addListener(async (downloadItem) => {
  const settings = await chrome.storage.local.get({
    interceptDownloads: false,
    interceptTorrents: false,
    captureTypes: DEFAULT_CAPTURE_TYPES,
    minSizeKb: 0,
    skipSites: ""
  });
  const keys = await recentClickKeys();
  if (keys.alt) {
    // The user asked the browser to keep this one. The second time for the same site,
    // stop capturing that site (it goes to "skip sites", editable in the options).
    rememberKeptInBrowser(downloadItem.referrer || downloadItem.url, settings.skipSites);
    return;
  }

  const isTorrent = downloadItem.url && (downloadItem.url.startsWith("magnet:") || downloadItem.url.endsWith(".torrent") || (downloadItem.filename && downloadItem.filename.endsWith(".torrent")));

  let wanted = keys.shift || (isTorrent && settings.interceptTorrents);
  if (!wanted && settings.interceptDownloads) {
    const types = settings.captureTypes.split(/\s+/).filter(Boolean);
    const ext = fileExtension(downloadItem);
    const typeOk = types.length === 0 || types.includes(ext);
    const size = downloadItem.fileSize > 0 ? downloadItem.fileSize : downloadItem.totalBytes;
    const sizeOk = !(settings.minSizeKb > 0 && size > 0 && size < settings.minSizeKb * 1024);
    let host = "";
    try {
      host = new URL(downloadItem.referrer || downloadItem.url).hostname.toLowerCase();
    } catch (_) {
      host = "";
    }
    const siteOk = !(host && settings.skipSites && siteMatches(host, settings.skipSites));
    wanted = typeOk && sizeOk && siteOk;
  }

  // Auto-capture is opt-in: a custom-protocol handoff cannot confirm that
  // the desktop app accepted the URL, so cancelling by default can lose downloads.
  if (wanted && downloadItem.url) {
    const allowedScheme = /^https?:/i.test(downloadItem.url) || /^magnet:/i.test(downloadItem.url);
    if (!allowedScheme) return;

    // Dispatch first. If the extension cannot even create the handoff tab,
    // leave the browser's original download untouched.
    sendDownloadToApp(downloadItem.url, (dispatched) => {
      if (!dispatched) return;
      // (the referrer below is the page that started the download)
      chrome.downloads.cancel(downloadItem.id, () => {
        if (chrome.runtime.lastError) return;
        chrome.downloads.erase({ id: downloadItem.id });
      });
    }, downloadItem.referrer || "");
  }
});

// Most file hosts only answer links that come with the page they were on (Referer) and
// the site's cookies, so they go along: idr://<url>&idr_ref=<page>&idr_cookie=<cookies>.
// Very long cookie lists are left out (the OS limits the hand-off's length).
const MAX_COOKIE_CHARS = 3000;

function cookieHeaderFor(url, done) {
  if (!chrome.cookies || !/^https?:/i.test(url)) {
    done("");
    return;
  }
  chrome.cookies.getAll({ url }, (cookies) => {
    if (chrome.runtime.lastError || !cookies) {
      done("");
      return;
    }
    const header = cookies.map((k) => `${k.name}=${k.value}`).join("; ");
    done(header.length <= MAX_COOKIE_CHARS ? header : "");
  });
}

// Hands a URL/magnet link off to the desktop app via the idr:// protocol handler.
// Opens it in a short-lived background tab: by the time we remove the tab, the
// browser has already dispatched the "Open RIDE?" OS prompt.
function sendDownloadToApp(url, onDispatched = () => {}, referrer = "") {
  if (/^https?:/i.test(url)) {
    cookieHeaderFor(url, (cookies) => handOff(url, onDispatched, referrer, cookies));
  } else {
    handOff(url, onDispatched, "", "");
  }
}

function handOff(url, onDispatched, referrer, cookies) {
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    showNotification("Unsupported download URL", "Enter a valid HTTP(S) URL or magnet link.");
    onDispatched(false);
    return;
  }

  if (!["http:", "https:", "magnet:"].includes(parsed.protocol)) {
    showNotification("Unsupported download URL", "Only HTTP, HTTPS, and magnet links are supported.");
    onDispatched(false);
    return;
  }

  let customSchemeUrl = `idr://${encodeURIComponent(url)}`;
  if (/^https?:/i.test(referrer || "")) customSchemeUrl += `&idr_ref=${encodeURIComponent(referrer)}`;
  if (cookies) customSchemeUrl += `&idr_cookie=${encodeURIComponent(cookies)}`;
  chrome.tabs.create({ url: customSchemeUrl, active: false }, (tab) => {
    if (chrome.runtime.lastError || !tab) {
      showNotification("Could Not Reach RIDE", url.length > 70 ? url.substring(0, 70) + "..." : url);
      onDispatched(false);
      return;
    }
    showNotification("Handoff requested", "Confirm that RIDE opens before relying on the transfer.");
    setTimeout(() => {
      chrome.tabs.remove(tab.id, () => void chrome.runtime.lastError);
    }, 1500);
    onDispatched(true);
  });
}

function showNotification(title, message) {
  chrome.notifications.create({
    type: "basic",
    iconUrl: "icons/icon48.png",
    title: title,
    message: message,
    priority: 1
  });
}

// ---- messages from the popup and content script -----------------------------------

chrome.runtime.onMessage.addListener((request, sender, sendResponse) => {
  if (request && request.type === "idr_click_keys") {
    chrome.storage.session.set({ idrClickKeys: { alt: !!request.alt, shift: !!request.shift, at: Date.now() } }, () => void chrome.runtime.lastError);
    return false;
  }
  if (request.action === "downloadUrl") {
    sendDownloadToApp(request.url, (dispatched) => {
      sendResponse({ success: dispatched });
    }, request.referrer || (sender.tab && sender.tab.url) || "");
    return true;
  }

  if (request.action === "getMedia") {
    const tabId = request.tabId ?? (sender.tab && sender.tab.id);
    // An embedded player reports its own frame; the tab's address is the fallback.
    const videoPage = [request.pageUrl, sender.tab && sender.tab.url].find((u) => u && isVideoPage(u)) || "";
    if (tabId == null) {
      sendResponse({ items: [], videoPage });
      return false;
    }
    getTabMedia(tabId).then((items) => sendResponse({ items, videoPage }));
    return true;
  }

  // The content script reports <video>/<audio> sources that are plain files.
  if (request.action === "reportElementMedia" && sender.tab && Array.isArray(request.urls)) {
    updateTabMedia(sender.tab.id, (items) => {
      let changed = false;
      for (const url of request.urls.slice(0, 20)) {
        if (items.some((i) => i.url === url)) continue;
        const media = classifyMedia(url, "");
        if (!media) continue;
        items.push({ url, name: nameFromUrl(url), kind: media.kind, type: media.type, size: 0, frame: "element", seenAt: Date.now() });
        changed = true;
      }
      return changed ? items.slice(-MAX_ITEMS_PER_TAB) : null;
    });
    return false;
  }

  if (request.action === "clearMedia") {
    updateTabMedia(request.tabId, () => []).then(() => sendResponse({ ok: true }));
    return true;
  }

  return false;
});

// Counts Alt-click "keep in browser" choices per site; at two the site joins skipSites.
function rememberKeptInBrowser(address, skipSites) {
  let host = "";
  try {
    host = new URL(address).hostname.toLowerCase();
  } catch (_) {
    return;
  }
  if (!host || (skipSites && siteMatches(host, skipSites))) return;
  chrome.storage.local.get({ keptInBrowser: {} }, (s) => {
    if (chrome.runtime.lastError) return;
    const kept = s.keptInBrowser || {};
    kept[host] = (kept[host] || 0) + 1;
    if (kept[host] >= 2) {
      delete kept[host];
      const sites = (skipSites || "").split(/\s+/).filter(Boolean);
      sites.push(host);
      chrome.storage.local.set({ keptInBrowser: kept, skipSites: sites.join(" ") }, () => void chrome.runtime.lastError);
      showNotification("Site skipped", host + " downloads now stay in the browser. Change it in the extension options.");
    } else {
      chrome.storage.local.set({ keptInBrowser: kept }, () => void chrome.runtime.lastError);
    }
  });
}
