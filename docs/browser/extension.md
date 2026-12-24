# Browser extension

Manifest V3, plain JavaScript, no build step. One extension, kept as six copies:
`browser/chrome`, `edge`, `brave`, `opera`, `firefox`, `safari`.

## Files

| File | Role |
| --- | --- |
| `background.js` | Service worker: context menus, optional download capture, `idr://` handoff, media detection, toolbar badge |
| `content.js` | "Download video" button over playing videos, with a quality picker |
| `popup.html/.js/.css` | Popup: add a link, media found on this page, toggles |
| `manifest.json` | Differs per browser on purpose (Firefox: `background.scripts` and a `gecko` id) |

## Handing a link to the app

`background.js` opens `idr://<encodeURIComponent(url)>` in a background tab and
closes it after 1.5 s. Windows passes the URL to `ride.exe`.

Most file hosts only answer a link that comes with the page it was on and the site's
cookies (signed, expiring or hotlink-protected links), so both go along:
`idr://<url>&idr_ref=<page>&idr_cookie=<cookies>`, each part percent-encoded (a raw `&`
only separates them). The page is the download's `referrer`, or the tab for the context
menu and popup. Cookies come from `chrome.cookies.getAll({ url })` (`cookies`
permission) and are left out above 3000 characters, because the OS limits the hand-off's
length. The app saves both per download and sends them on every request and resume; an
older extension that sends only the URL still works.

A custom protocol can't confirm that the app accepted the link, so:

- Messages say "handoff requested", never "download started".
- Capturing browser downloads is **off by default**. When it's on, the browser's own
  download is cancelled only after the handoff tab was created.
- Only `http:`, `https:` and `magnet:` links are forwarded.

## Video and audio detection

- `webRequest.onHeadersReceived` watches responses in each tab. It records:
  - **files:** `video/*`, `audio/*`, or a media extension, at least 256 KB;
  - **streams:** HLS (`.m3u8`) and DASH (`.mpd`) playlists.

  It skips stream fragments (`.ts`, `.m4s`, `range=` query parameters).
- The list is kept per tab in `chrome.storage.session` (it survives the service worker
  being suspended). It's cleared on navigation, and its size is shown as the toolbar
  badge.
- `content.js` shows a green button above a hovered or playing video (200×110 px or
  larger). One file sends straight away; several open a picker sorted by size.
  "Hide on this site" stores the host in `videoButtonOff`.
- On video sites (YouTube, Vimeo and the others the app knows) the button and popup send the
  page address, because the streams a player loads aren't usable on their own.
- **Download All Media on Page** sends the detected media, not the page.
- For players that use `blob:` sources, the video context menu sends the largest
  detected file instead.
- HLS/DASH entries can be sent like files; the desktop app saves each as one video.
  DRM-protected media isn't supported and won't be.

## Settings (`chrome.storage.local`)

`interceptDownloads`, `interceptTorrents` (both off by default), `videoButton` (on),
and `videoButtonOff` (list of hosts).

## Keeping the six copies in sync

Edit `browser/chrome/` first, then copy:

- `popup.js`, `content.js`, `popup.html` and `popup.css` are identical in every copy.
- `background.js` is identical except for extra header comments in `firefox/` and
  `safari/`.
- Manifests are edited one by one. Any manifest using `chrome.scripting` needs the
  `scripting` permission. Media detection needs `webRequest` and `<all_urls>`; the
  hand-off needs `cookies`.

CI (`build-core.yml`) runs `node --check` on each script and fails on any drift.

## Trying it

The tests run on Node with a fake `chrome` object: `node --test core/tests/plugin/*.test.js`.

Load `browser/<name>/` as an unpacked extension (Developer mode). To test without
your normal profile, use a temporary browser profile, for example
`msedge --user-data-dir=<temp> --load-extension=<path>`.

## Installing it from the app

The app carries the extension (`BrowserExtensionServiceImpl`, built in with `include_bytes!`).
Help › **Add to your browser…** saves it to `%APPDATA%\RIDE\browser-extension\`, opens the
browser, copies the address of its extensions page and shows the steps left. Browsers don't let
other programs add an extension or open that page, so the last clicks are the user's. The saved
copy is refreshed when a newer app starts.

## Options page

The Options page (popup › "Capture options…", or the browser's extension options):

- **Send browser downloads to the app** (off by default) and **always send .torrent /
  magnet links**.
- **File types**: only these extensions are sent (empty = all).
- **Minimum size** in KB (when the browser knows the size).
- **Never from these sites**: `*.example.com` patterns; a plain `example.com` also covers
  its subdomains.
- **Download button on videos**: on or off, and the sites where it stays hidden.
- **Reset to defaults**.
- **Keys**: hold **Alt** while clicking a link to let the browser keep the download;
  hold **Shift** to send it to the app even when sending is off. `content.js` reports
  the keys on link clicks; `background.js` uses them for 4 seconds.
