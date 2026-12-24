// Options page: what the extension sends to the desktop app.
const DEFAULT_TYPES =
  "zip rar 7z tar gz bz2 xz iso img exe msi dmg pkg apk deb rpm appimage " +
  "mp4 mkv avi mov wmv webm flv m4v mp3 m4a flac wav ogg aac opus pdf epub torrent";

const defaults = {
  interceptDownloads: false,
  interceptTorrents: false,
  captureTypes: DEFAULT_TYPES,
  minSizeKb: 0,
  skipSites: "",
  videoButton: true,
  videoButtonOff: []
};

const $ = (id) => document.getElementById(id);

function show(s) {
  $("interceptDownloads").checked = s.interceptDownloads;
  $("interceptTorrents").checked = s.interceptTorrents;
  $("captureTypes").value = s.captureTypes;
  $("minSizeKb").value = s.minSizeKb;
  $("skipSites").value = s.skipSites;
  $("videoButton").checked = s.videoButton !== false;
  $("videoButtonOff").value = s.videoButtonOff.join("\n");
}

function saved(message) {
  $("saved").textContent = message;
  setTimeout(() => ($("saved").textContent = ""), 1500);
}

chrome.storage.local.get(defaults, show);

$("reset").addEventListener("click", () => {
  chrome.storage.local.set(defaults, () => {
    show(defaults);
    saved("Defaults restored");
  });
});

$("save").addEventListener("click", () => {
  const types = $("captureTypes").value.toLowerCase().replace(/[.,;]/g, " ").split(/\s+/).filter(Boolean).join(" ");
  const size = Math.max(0, parseInt($("minSizeKb").value, 10) || 0);
  chrome.storage.local.set(
    {
      interceptDownloads: $("interceptDownloads").checked,
      interceptTorrents: $("interceptTorrents").checked,
      captureTypes: types,
      minSizeKb: size,
      skipSites: $("skipSites").value.trim(),
      videoButton: $("videoButton").checked,
      videoButtonOff: $("videoButtonOff").value.toLowerCase().split(/[\s,]+/).filter(Boolean)
    },
    () => {
      $("captureTypes").value = types;
      $("minSizeKb").value = size;
      saved("Saved");
    }
  );
});
