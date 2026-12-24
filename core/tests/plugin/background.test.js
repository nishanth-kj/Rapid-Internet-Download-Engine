// Browser extension service worker. Run: node --test core/tests/plugin/
const test = require("node:test");
const assert = require("node:assert/strict");
const { fakeChrome, load, settle, send, decode } = require("./fake_chrome.js");

function start(options) {
  const chrome = fakeChrome(options);
  const worker = load("background.js", { chrome });
  return { chrome, worker, sent: () => chrome.calls.tabs.map((t) => decode(t.url)) };
}

const header = (name, value) => ({ name, value });
function respond(chrome, over = {}) {
  chrome.webRequest.onHeadersReceived.fire({
    tabId: 1, frameId: 0, statusCode: 200, url: "https://cdn.example/a.mp4",
    responseHeaders: [header("Content-Type", "video/mp4"), header("Content-Length", "5000000")], ...over,
  });
}
const media = (chrome, tabId = 1) => send(chrome, { action: "getMedia", tabId }).then((r) => r.items);

test("classifies files, streams and fragments", () => {
  const { worker } = start();
  const kind = (url, mime) => { const m = worker.classifyMedia(url, mime); return m && `${m.kind} ${m.type}`; };
  assert.equal(kind("https://x.example/a.mp4", ""), "video MP4");
  assert.equal(kind("https://x.example/a.mp3", ""), "audio MP3");
  assert.equal(kind("https://x.example/play", "audio/mpeg; q=1"), "audio MPEG");
  assert.equal(kind("https://x.example/live.m3u8", ""), "hls HLS stream");
  assert.equal(kind("https://x.example/x", "application/vnd.apple.mpegurl"), "hls HLS stream");
  assert.equal(kind("https://x.example/m.mpd", ""), "dash DASH stream");
  assert.equal(kind("https://x.example/1.ts", "video/mp2t"), null);
  assert.equal(kind("https://x.example/v?range=0-99", "video/mp4"), null);
  assert.equal(kind("https://x.example/page", "text/html"), null);
  assert.equal(kind("ftp://x.example/a.mp4", ""), null);
  assert.equal(kind("nonsense", ""), null);
});

test("reads the size from Content-Range, then Content-Length", () => {
  const { worker } = start();
  assert.equal(worker.responseSize([header("Content-Range", "bytes 0-9/1234")], 206), 1234);
  assert.equal(worker.responseSize([header("content-length", "77")], 200), 77);
  assert.equal(worker.responseSize([header("content-length", "77")], 206), 0);
  assert.equal(worker.responseSize(undefined, 200), 0);
});

test("names a link after its file, else its host", () => {
  const { worker } = start();
  assert.equal(worker.nameFromUrl("https://x.example/d/My%20File.zip?x=1"), "My File.zip");
  assert.equal(worker.nameFromUrl("https://x.example/"), "x.example");
  assert.equal(worker.nameFromUrl("nonsense"), "nonsense");
});

test("lists a tab's media once, with the largest size, and clears it on navigation", async () => {
  const { chrome } = start();
  respond(chrome);
  respond(chrome, { responseHeaders: [header("Content-Type", "video/mp4"), header("Content-Length", "9000000")] });
  respond(chrome, { url: "https://cdn.example/tiny.mp4", responseHeaders: [header("Content-Type", "video/mp4"), header("Content-Length", "10")] });
  respond(chrome, { url: "https://cdn.example/fail.mp4", statusCode: 404 });
  respond(chrome, { url: "https://cdn.example/none.mp4", tabId: -1 });
  respond(chrome, { url: "https://cdn.example/page", responseHeaders: [header("Content-Type", "text/html")] });
  await settle();
  const items = await media(chrome);
  assert.deepEqual(items.map((i) => [i.url, i.size]), [["https://cdn.example/a.mp4", 9000000]]);
  assert.equal(chrome.calls.badges.at(-1).text, "1");

  chrome.tabs.onUpdated.fire(1, { status: "loading", url: "https://other.example/" });
  await settle();
  assert.deepEqual(await media(chrome), []);
});

test("forgets a closed tab and clears on request", async () => {
  const { chrome } = start();
  respond(chrome);
  await settle();
  chrome.tabs.onRemoved.fire(1);
  assert.deepEqual(await media(chrome), []);
  respond(chrome);
  await settle();
  assert.deepEqual(await send(chrome, { action: "clearMedia", tabId: 1 }), { ok: true });
  assert.deepEqual(await media(chrome), []);
  assert.deepEqual(await send(chrome, { action: "getMedia" }), { items: [], videoPage: "" });
});

test("accepts plain-file sources reported by the page", async () => {
  const { chrome } = start();
  const sender = { tab: { id: 1 } };
  const urls = ["https://x.example/a.webm", "https://x.example/page"];
  await send(chrome, { action: "reportElementMedia", urls }, sender);
  await send(chrome, { action: "reportElementMedia", urls }, sender);
  assert.deepEqual((await media(chrome)).map((i) => i.url), ["https://x.example/a.webm"]);
});

test("hands a link over with its page and cookies, then closes the tab", async () => {
  const { chrome, sent } = start({ cookies: [{ name: "a", value: "1" }, { name: "b", value: "2" }] });
  const reply = await send(chrome, { action: "downloadUrl", url: "https://f.example/a.zip?x=1&y=2" }, { tab: { id: 1, url: "https://site.example/p" } });
  assert.deepEqual(reply, { success: true });
  assert.deepEqual(sent(), [{ url: "https://f.example/a.zip?x=1&y=2", idr_ref: "https://site.example/p", idr_cookie: "a=1; b=2" }]);
  assert.equal(chrome.calls.tabs[0].active, false);
  assert.equal(chrome.calls.removedTabs.length, 1);
});

test("leaves out cookies that are too long and magnets' extras", async () => {
  const { chrome, sent } = start({ cookies: [{ name: "a", value: "x".repeat(4000) }] });
  await send(chrome, { action: "downloadUrl", url: "https://f.example/a.zip" });
  await send(chrome, { action: "downloadUrl", url: "magnet:?xt=urn:btih:abc", referrer: "https://site.example/" });
  assert.deepEqual(sent(), [{ url: "https://f.example/a.zip" }, { url: "magnet:?xt=urn:btih:abc" }]);
});

test("refuses other schemes and reports a failed hand-off", async () => {
  const bad = start();
  assert.deepEqual(await send(bad.chrome, { action: "downloadUrl", url: "file:///c:/x" }), { success: false });
  assert.deepEqual(await send(bad.chrome, { action: "downloadUrl", url: "nonsense" }), { success: false });
  assert.equal(bad.chrome.calls.tabs.length, 0);
  const failing = start({ failTabs: true });
  assert.deepEqual(await send(failing.chrome, { action: "downloadUrl", url: "https://f.example/a" }), { success: false });
});

test("skip-site patterns", () => {
  const { worker } = start();
  assert.ok(worker.siteMatches("a.example.com", "*.example.com"));
  assert.ok(!worker.siteMatches("example.com", "*.example.com"));
  assert.ok(worker.siteMatches("a.example.com", "other.net, example.com"));
  assert.ok(!worker.siteMatches("badexample.com", "example.com"));
  assert.ok(worker.wildcardMatch("a*b*c", "a1b2c"));
  assert.ok(!worker.wildcardMatch("a*x*c", "a1b2c"));
  assert.ok(!worker.wildcardMatch("b*", "abc"));
});

const zip = (over = {}) => ({ id: 7, url: "https://f.example/a.zip", referrer: "https://site.example/p", fileSize: 5000000, ...over });
async function capture(local, item = zip(), keys) {
  const s = start({ local });
  if (keys) await send(s.chrome, { type: "idr_click_keys", ...keys });
  s.chrome.downloads.onCreated.fire(item);
  await settle();
  return { ...s, taken: s.chrome.calls.cancelled.length === 1 };
}

test("capture is off by default and follows the options", async () => {
  assert.equal((await capture({})).taken, false);
  const on = await capture({ interceptDownloads: true });
  assert.equal(on.taken, true);
  assert.deepEqual(on.chrome.calls.erased, [7]);
  assert.equal(on.sent()[0].idr_ref, "https://site.example/p");
  assert.equal((await capture({ interceptDownloads: true, captureTypes: "mp4" })).taken, false);
  assert.equal((await capture({ interceptDownloads: true, captureTypes: "" })).taken, true);
  assert.equal((await capture({ interceptDownloads: true, minSizeKb: 9000 })).taken, false);
  assert.equal((await capture({ interceptDownloads: true, skipSites: "site.example" })).taken, false);
  assert.equal((await capture({ interceptDownloads: true, captureTypes: "" }, zip({ url: "blob:https://x/1" }))).taken, false);
});

test("torrent capture works on its own", async () => {
  const torrent = zip({ url: "https://f.example/a.torrent" });
  assert.equal((await capture({ interceptTorrents: true }, torrent)).taken, true);
  assert.equal((await capture({ interceptTorrents: true })).taken, false);
});

test("a failed hand-off leaves the browser's download running", async () => {
  const { chrome } = start({ local: { interceptDownloads: true }, failTabs: true });
  chrome.downloads.onCreated.fire(zip());
  await settle();
  assert.deepEqual(chrome.calls.cancelled, []);
});

test("Shift sends, Alt keeps, and two Alt clicks skip the site", async () => {
  assert.equal((await capture({}, zip(), { shift: true })).taken, true);
  const s = await capture({ interceptDownloads: true }, zip(), { alt: true });
  assert.equal(s.taken, false);
  await send(s.chrome, { type: "idr_click_keys", alt: true });
  s.chrome.downloads.onCreated.fire(zip());
  await settle();
  assert.equal(s.chrome.storage.local.data.skipSites, "site.example");
});

async function menu(id, info, options = {}, tab = { id: 1, url: "https://site.example/p" }) {
  const s = start(options);
  if (options.seen) for (const url of options.seen) respond(s.chrome, { url });
  await settle();
  await Promise.all(s.chrome.contextMenus.onClicked.fire({ menuItemId: id, pageUrl: "https://site.example/p", ...info }, tab));
  await settle();
  return s;
}

test("creates its menus once and keeps the video button setting", async () => {
  const { chrome } = start();
  chrome.runtime.onInstalled.fire();
  await settle();
  assert.equal(chrome.calls.menus.length, 3);
  assert.equal(chrome.storage.local.data.videoButton, true);
});

test("menu: a link, and a player that streams from memory", async () => {
  const link = await menu("idr_download_link", { linkUrl: "https://f.example/a.zip" });
  assert.equal(link.sent()[0].url, "https://f.example/a.zip");
  const player = { mediaType: "video", srcUrl: "blob:https://site.example/1" };
  const seen = await menu("idr_download_link", player, { seen: ["https://cdn.example/a.mp4"] });
  assert.equal(seen.sent()[0].url, "https://cdn.example/a.mp4");
  const none = await menu("idr_download_link", player);
  assert.equal(none.sent().length, 0);
  assert.equal(none.chrome.calls.notes[0].title, "No downloadable file found");
});

// ---- fixed bugs --------------------------------------------------------------------

test("menu: 'Download All Media on Page' sends the media, not the page", async () => {
  const s = await menu("idr_download_page", {}, { seen: ["https://cdn.example/a.mp4", "https://cdn.example/b.mp3"] });
  assert.deepEqual(s.sent().map((x) => x.url).sort(), ["https://cdn.example/a.mp4", "https://cdn.example/b.mp3"]);
  const empty = await menu("idr_download_page", {});
  assert.equal(empty.sent().length, 0);
  assert.equal(empty.chrome.calls.notes.length, 1);
});

test("menu: on a video site the page itself is sent", async () => {
  const page = "https://www.youtube.com/watch?v=aqz-KE-bpKQ";
  const tab = { id: 1, url: page };
  for (const [id, info] of [["idr_download_page", {}], ["idr_download_link", { mediaType: "video", srcUrl: "blob:https://www.youtube.com/1" }]]) {
    const s = await menu(id, { ...info, pageUrl: page }, { seen: ["https://r1.googlevideo.com/videoplayback.mp4"] }, tab);
    assert.deepEqual(s.sent().map((x) => x.url), [page]);
  }
});

test("offers the page as a video on video sites only", async () => {
  const { chrome, worker } = start();
  assert.ok(worker.isVideoPage("https://www.youtube.com/watch?v=aqz-KE-bpKQ"));
  assert.ok(worker.isVideoPage("https://youtu.be/aqz-KE-bpKQ"));
  assert.ok(worker.isVideoPage("https://www.youtube.com/shorts/aqz-KE-bpKQ"));
  assert.ok(worker.isVideoPage("https://vimeo.com/1084537"));
  assert.ok(!worker.isVideoPage("https://www.youtube.com/"));
  assert.ok(!worker.isVideoPage("https://www.youtube.com/feed/subscriptions"));
  assert.ok(!worker.isVideoPage("https://notyoutube.com/watch?v=1"));
  assert.ok(!worker.isVideoPage("nonsense"));
  const reply = await send(chrome, { action: "getMedia", tabId: 1, pageUrl: "https://youtu.be/aqz-KE-bpKQ" });
  assert.equal(reply.videoPage, "https://youtu.be/aqz-KE-bpKQ");
  assert.equal((await send(chrome, { action: "getMedia", tabId: 1, pageUrl: "https://x.example/" })).videoPage, "");
});

test("still sends the link when cookies can't be read", async () => {
  const none = start({ cookies: null });
  await send(none.chrome, { action: "downloadUrl", url: "https://f.example/a.zip" });
  const missing = start();
  delete missing.chrome.cookies;
  await send(missing.chrome, { action: "downloadUrl", url: "https://f.example/a.zip" });
  for (const s of [none, missing]) assert.deepEqual(s.sent(), [{ url: "https://f.example/a.zip" }]);
});

test("odd addresses and messages are ignored safely", async () => {
  const broken = zip({ url: "nonsense.zip", referrer: "" });
  assert.equal((await capture({ interceptDownloads: true, skipSites: "a.example" }, broken)).taken, false);
  const kept = await capture({ interceptDownloads: true }, broken, { alt: true });
  assert.equal(kept.chrome.storage.local.data.keptInBrowser, undefined);
  const { chrome } = start();
  assert.equal(await send(chrome, { action: "unknown" }), undefined);
  respond(chrome);
  respond(chrome);
  await settle();
  assert.equal((await media(chrome)).length, 1);
});
