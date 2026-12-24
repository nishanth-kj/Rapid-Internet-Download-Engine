// Popup, options page and on-video button. Run: node --test "core/tests/plugin/*.test.js"
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const assert = require("node:assert/strict");
const { fakeChrome, load, settle } = require("./fake_chrome.js");
const { Element, fakePage } = require("./fake_page.js");

// Messages a page sends, answered by `reply`.
function listen(chrome, reply = () => ({})) {
  const messages = [];
  chrome.runtime.sendMessage = (m, cb) => {
    messages.push(JSON.parse(JSON.stringify(m)));
    if (cb) cb(reply(m));
  };
  return messages;
}

async function popup({ tab = { id: 5, url: "https://site.example/p", title: "A page" }, items = [], videoPage = "", success = true, clipboard = "", ...options } = {}) {
  const chrome = fakeChrome({ tabs: tab ? [tab] : [], ...options });
  const messages = listen(chrome, (m) => (m.action === "getMedia" ? { items: structuredClone(items), videoPage } : { success }));
  const page = fakePage();
  const window = { location: { href: "" } };
  const copied = [];
  const navigator = { clipboard: {
    readText: async () => { if (clipboard === null) throw new Error("denied"); return clipboard; },
    writeText: async (t) => { if (clipboard === null) throw new Error("denied"); copied.push(t); },
  } };
  const scope = load("popup.js", { chrome, document: page.document, window, navigator });
  await page.document.fire("DOMContentLoaded");
  await settle();
  return { chrome, messages, scope, window, copied, ...page, sent: () => messages.filter((m) => m.action === "downloadUrl"), toast: () => page.$("toast").textContent };
}

test("popup: sends a typed link and refuses bad ones", async () => {
  const p = await popup();
  for (const [typed, toast] of [["", "Enter an HTTP"], ["nonsense", "Enter a valid URL"], ["ftp://x.example/a", "Only HTTP"]]) {
    p.$("urlInput").value = typed;
    await p.$("downloadBtn").click();
    assert.ok(p.toast().startsWith(toast), p.toast());
  }
  assert.equal(p.sent().length, 0);
  p.$("urlInput").value = " https://f.example/a.zip ";
  await p.$("downloadBtn").click();
  assert.equal(p.sent()[0].url, "https://f.example/a.zip");
  assert.equal(p.sent()[0].referrer, "", "an unrelated page isn't told to the server");
  assert.equal(p.$("urlInput").value, "");
});

test("popup: keeps the link when the hand-off fails", async () => {
  const p = await popup({ success: false });
  p.$("urlInput").value = "https://f.example/a.zip";
  await p.$("downloadBtn").click();
  assert.equal(p.$("urlInput").value, "https://f.example/a.zip");
  assert.match(p.toast(), /Could not start/);
});

test("popup: paste, open app and options link", async () => {
  const p = await popup({ clipboard: "https://f.example/x" });
  await p.$("pasteBtn").click();
  assert.equal(p.$("urlInput").value, "https://f.example/x");
  await p.$("openAppBtn").click();
  assert.equal(p.window.location.href, "idr://open");
  await p.$("optionsLink").click();
  assert.equal(p.chrome.calls.optionsOpened, 1);
  const denied = await popup({ clipboard: null });
  await denied.$("pasteBtn").click();
  assert.equal(denied.toast(), "Unable to read clipboard");
});

test("popup: switches are loaded and saved", async () => {
  const p = await popup({ local: { interceptDownloads: true, videoButton: false } });
  assert.deepEqual([p.$("interceptToggle").checked, p.$("torrentToggle").checked, p.$("videoButtonToggle").checked], [true, false, false]);
  for (const [id, key] of [["interceptToggle", "interceptDownloads"], ["torrentToggle", "interceptTorrents"], ["videoButtonToggle", "videoButton"]]) {
    for (const on of [true, false]) {
      p.$(id).checked = on;
      await p.$(id).fire("change");
      assert.equal(p.chrome.storage.local.data[key], on);
    }
  }
});

test("popup: lists media, copies links and sends them with their page", async () => {
  const items = [
    { url: "https://cdn.example/s.m3u8", name: "s.m3u8", kind: "hls", type: "HLS stream", size: 0 },
    { url: "https://cdn.example/a.mp4", name: "a.mp4", kind: "video", type: "MP4", size: 3 * 1024 * 1024 },
  ];
  const p = await popup({ items });
  const rows = p.$("mediaList").children;
  assert.deepEqual(rows.map((r) => r.title), ["https://cdn.example/a.mp4", "https://cdn.example/s.m3u8"]);
  assert.match(rows[0].textContent, /Video · 3\.0 MB · cdn\.example/);
  assert.match(rows[1].textContent, /Streaming playlist/);
  assert.equal(p.$("appStatus").textContent, "1 media found");
  await rows[0].find("Copy").click();
  assert.deepEqual(p.copied, ["https://cdn.example/a.mp4"]);
  await rows[0].find("Download").click();
  assert.deepEqual(p.sent(), [{ action: "downloadUrl", url: "https://cdn.example/a.mp4", referrer: "https://site.example/p" }]);
  const denied = await popup({ items, clipboard: null });
  await denied.$("mediaList").children[0].find("Copy").click();
  assert.equal(denied.toast(), "Couldn't copy the link");
});

test("popup: offers the page's video first on YouTube", async () => {
  const url = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
  const p = await popup({ tab: { id: 5, url, title: "Big Buck Bunny" }, videoPage: url, items: [{ url: "https://r1.googlevideo.com/x", name: "x", kind: "video", type: "MP4", size: 1 }] });
  assert.equal(p.messages[0].pageUrl, url);
  const first = p.$("mediaList").children[0];
  assert.match(first.textContent, /Big Buck Bunny.*Video on this page/);
  await first.find("Download").click();
  assert.equal(p.sent()[0].url, url);
});

test("popup: scans links, then clears", async () => {
  const p = await popup({ pageLinks: ["https://f.example/a.zip", "magnet:?xt=urn:btih:abc&dn=My+Name"] });
  assert.match(p.$("mediaList").textContent, /Nothing found yet/);
  await p.$("downloadPageMediaBtn").click();
  assert.match(p.toast(), /Found 2 file/);
  assert.match(p.$("mediaList").textContent, /a\.zip.*My Name/);
  await p.$("clearMediaBtn").click();
  assert.ok(p.messages.some((m) => m.action === "clearMedia" && m.tabId === 5));
  assert.match(p.$("mediaList").textContent, /Nothing found yet/);
  const none = await popup();
  await none.$("downloadPageMediaBtn").click();
  assert.match(none.toast(), /No downloadable/);
});

test("popup: works without a tab", async () => {
  const p = await popup({ tab: null });
  await p.$("downloadPageMediaBtn").click();
  await p.$("clearMediaBtn").click();
  assert.match(p.$("mediaList").textContent, /Nothing found yet/);
});

test("popup: sites with a hidden button can be shown again", async () => {
  const p = await popup({ local: { videoButtonOff: ["a.example"] } });
  assert.match(p.$("hiddenSites").textContent, /a\.example/);
  await p.$("hiddenSites").find("Show everywhere").click();
  await settle();
  assert.deepEqual(p.chrome.storage.local.data.videoButtonOff, []);
  assert.equal(p.$("hiddenSites").textContent, "");
});

test("popup: reports extension errors", async () => {
  const p = await popup();
  p.chrome.runtime.lastError = { message: "gone" };
  p.$("urlInput").value = "https://f.example/a.zip";
  await p.$("downloadBtn").click();
  assert.match(p.toast(), /Could not contact/);
  await p.$("downloadPageMediaBtn").click();
  assert.match(p.toast(), /can't be scanned/);
  await p.$("clearMediaBtn").click();
});

test("popup: helpers", async () => {
  const { scope } = await popup();
  assert.equal(scope.kindLabel("other"), "File");
  assert.equal(scope.fmtSize(0), "size unknown");
  assert.equal(scope.fmtSize(500), "500 B");
  assert.equal(scope.hostOf("nonsense"), "");
  assert.equal(scope.nameFromUrl("nonsense"), "nonsense");
  assert.equal(scope.nameFromUrl("https://f.example/"), "f.example");
  assert.equal(scope.nameFromUrl("magnet:?xt=1"), "Magnet link");
  assert.equal(scope.nameFromUrl("magnet:?dn=100%"), "100%");
  assert.equal(scope.typeFromUrl("magnet:?x"), "MAGNET");
  assert.equal(scope.typeFromUrl("https://f.example/a.zip?x"), "ZIP");
  assert.equal(scope.typeFromUrl("https://f/abc"), "FILE");
});

test("popup: the page scan keeps file links only", async () => {
  const p = await popup();
  const links = [{ href: "https://f.example/a.zip" }, { href: "https://f.example/a.zip" }, { href: "https://f.example/page" }, { href: "magnet:?xt=1" },
    { currentSrc: "https://f.example/v.mp4" }, { src: "blob:https://x/1" }, { href: "https://[bad.zip" }, {}];
  p.document.querySelectorAll = () => links;
  assert.deepEqual([...p.scope.extractMediaUrls()], ["https://f.example/a.zip", "magnet:?xt=1", "https://f.example/v.mp4"]);
});

test("options: loads, cleans up, saves and resets", async () => {
  const chrome = fakeChrome({ local: { interceptDownloads: true, minSizeKb: 5, videoButtonOff: ["a.example"] } });
  const page = fakePage();
  load("options.js", { chrome, document: page.document });
  await settle();
  const { $ } = page;
  assert.equal($("interceptDownloads").checked, true);
  assert.equal($("minSizeKb").value, 5);
  assert.equal($("videoButton").checked, true);
  assert.equal($("videoButtonOff").value, "a.example");
  assert.match($("captureTypes").value, /^zip rar/);

  $("captureTypes").value = ".ZIP, .Mp4;iso";
  $("minSizeKb").value = "-3";
  $("skipSites").value = " *.example.com ";
  $("interceptTorrents").checked = true;
  $("videoButton").checked = false;
  $("videoButtonOff").value = "B.example, c.example";
  await $("save").click();
  await settle();
  assert.deepEqual(chrome.storage.local.data, { interceptDownloads: true, interceptTorrents: true, captureTypes: "zip mp4 iso", minSizeKb: 0, skipSites: "*.example.com", videoButton: false, videoButtonOff: ["b.example", "c.example"] });
  assert.equal($("captureTypes").value, "zip mp4 iso");

  await $("reset").click();
  await settle();
  assert.equal(chrome.storage.local.data.interceptDownloads, false);
  assert.equal(chrome.storage.local.data.videoButton, true);
  assert.equal($("videoButtonOff").value, "");
});

// The on-video button, with one player on the page.
async function button({ href = "https://site.example/p", media = {}, success = true, ...options } = {}) {
  const chrome = fakeChrome(options);
  const messages = listen(chrome, (m) => (m.action === "getMedia" ? { items: [], videoPage: "", ...media } : { success }));
  class HTMLMediaElement extends Element {}
  const video = Object.assign(new HTMLMediaElement("video"), { isConnected: true, currentSrc: "https://cdn.example/a.mp4", src: "blob:x" });
  const page = fakePage();
  page.document.querySelectorAll = () => [video];
  const window = new Element("window");
  const timers = [];
  load("content.js", {
    chrome, window, document: page.document, HTMLMediaElement, location: new URL(href), innerWidth: 1000, innerHeight: 800,
    addEventListener: (t, fn) => window.addEventListener(t, fn), setTimeout: (fn) => timers.push(fn), clearTimeout: () => timers.splice(0),
  });
  await settle();
  const hover = (target = video, at = {}) => page.document.fire("mouseover", { target, ...at });
  await hover();
  const root = page.document.documentElement.children[0]?.shadow;
  return { chrome, messages, video, window, hover, timers, document: page.document, wrap: root?.parts[".wrap"], btn: root?.parts[".btn"], menu: root?.parts[".menu"],
    label: () => root.parts[".label"].textContent, close: root?.parts[".close"], sent: () => messages.filter((m) => m.action === "downloadUrl").map((m) => m.url) };
}
const file = (name, size, kind = "video") => ({ url: `https://cdn.example/${name}`, name, kind, type: "MP4", size });
const shown = (b) => b.wrap.classList.contains("show");

test("button: appears on a video and reports its source", async () => {
  const b = await button();
  assert.ok(shown(b));
  assert.equal(b.label(), "Download video");
  assert.deepEqual(b.messages[0], { action: "reportElementMedia", urls: ["https://cdn.example/a.mp4"] });
});

test("button: on YouTube one click sends the page", async () => {
  const page = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
  const b = await button({ href: page, media: { items: [file("fragment", 5)], videoPage: page } });
  await b.btn.click();
  assert.equal(b.messages.find((m) => m.action === "getMedia").pageUrl, page);
  assert.deepEqual(b.sent(), [page]);
  assert.equal(b.label(), "Sent to downloader");
  b.timers.forEach((fn) => fn());
});

test("button: one file goes straight away; a failure is shown", async () => {
  const b = await button({ media: { items: [file("a.mp4", 5)] }, success: false });
  await b.btn.click();
  assert.deepEqual(b.sent(), ["https://cdn.example/a.mp4"]);
  assert.equal(b.label(), "Couldn't hand off");
});

test("button: several files open a menu, largest first", async () => {
  const stream = { url: "https://cdn.example/s.m3u8", name: "s.m3u8", kind: "hls", type: "HLS stream", size: 0 };
  const b = await button({ media: { items: [file("s.mp3", 9e6, "audio"), file("a.mp4", 500), file("b.mp4", 3e6), stream] } });
  await b.btn.click();
  assert.ok(b.menu.classList.contains("show"));
  assert.deepEqual(b.menu.children.slice(0, 4).map((c) => c.title), ["b.mp4", "a.mp4", "s.mp3", "s.m3u8"].map((n) => `https://cdn.example/${n}`));
  await b.menu.children[0].click();
  await b.menu.children[3].click();
  assert.deepEqual(b.sent(), ["https://cdn.example/b.mp4", "https://cdn.example/s.m3u8"]);
  await b.btn.click();
  await b.btn.click();
  assert.ok(!b.menu.classList.contains("show"), "a second click closes it");
  await b.btn.click();
  await b.document.click({ composedPath: () => [] });
  assert.ok(!b.menu.classList.contains("show"), "a click elsewhere closes it");
});

test("button: explains an empty list and can be hidden on a site", async () => {
  const b = await button();
  await b.btn.click();
  assert.match(b.menu.textContent, /No downloadable file seen yet/);
  await b.menu.find("Hide on site.example").click();
  await settle();
  assert.deepEqual(b.chrome.storage.local.data.videoButtonOff, ["site.example"]);
  assert.ok(!shown(b));
  await b.hover();
  assert.ok(!shown(b));
});

test("button: stays away when turned off or the video is small", async () => {
  assert.equal((await button({ local: { videoButton: false } })).wrap, undefined);
  const b = await button();
  await b.btn.click({ composedPath: () => [b.close] });
  assert.ok(!shown(b));
  b.video.box = { left: 0, top: 0, right: 50, bottom: 50, width: 50, height: 50 };
  await b.hover();
  assert.ok(!shown(b));
});

test("button: follows the page: overlays, leaving, playing, scrolling, full screen", async () => {
  const b = await button();
  await b.hover(new Element(), { clientX: 900, clientY: 10 });
  b.timers.forEach((fn) => fn());
  assert.ok(!shown(b), "hides after leaving");
  await b.hover(new Element(), { clientX: 100, clientY: 200 });
  assert.ok(shown(b), "found under a player's overlay");
  await b.wrap.fire("mouseenter");
  await b.wrap.fire("mouseleave");
  await b.document.fire("play", { target: b.video });
  await b.window.fire("scroll");
  await b.window.fire("resize");
  assert.ok(shown(b));
  await b.document.fire("fullscreenchange");
  assert.ok(!shown(b));
  await b.hover();
  b.video.isConnected = false;
  await b.window.fire("scroll");
  assert.ok(!shown(b), "gone with its video");
});

test("button: reports Alt and Shift clicks on links", async () => {
  const b = await button();
  const link = Object.assign(new Element("a"), { closest: () => link });
  await b.document.click({ target: link, altKey: true, shiftKey: false });
  await b.document.click({ target: link, altKey: false, shiftKey: false });
  await b.document.click({ target: { closest: () => null }, shiftKey: true });
  assert.deepEqual(b.messages.filter((m) => m.type), [{ type: "idr_click_keys", alt: true, shift: false }]);
});

test("button: a click still works after the extension was reloaded", async () => {
  const b = await button();
  b.chrome.runtime.sendMessage = () => { throw new Error("Extension context invalidated."); };
  const link = Object.assign(new Element("a"), { closest: () => link });
  await assert.doesNotReject(b.document.click({ target: link, altKey: true }));
});

// The scripts look their elements up as they start, so the page must have them by then.
for (const page of ["popup", "options"]) {
  test(`${page}.html has every element its script uses, above the script`, () => {
    const folder = path.join(__dirname, "../../../browser/chrome");
    const html = fs.readFileSync(path.join(folder, `${page}.html`), "utf8");
    const above = html.slice(0, html.indexOf(`<script src="${page}.js"`));
    const script = fs.readFileSync(path.join(folder, `${page}.js`), "utf8");
    const used = [...script.matchAll(/(?:getElementById|\$)\("([^"]+)"\)/g)].map((m) => m[1]);
    assert.ok(used.length > 0);
    assert.deepEqual(used.filter((id) => !above.includes(`id="${id}"`)), []);
  });
}
