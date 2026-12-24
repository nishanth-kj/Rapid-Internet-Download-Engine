# Desktop UI

Built with Iced 0.13 in `core/src/ui/`. The layout follows classic download managers:
menu bar, toolbar, category tree, sortable list, details pane and status bar.

## Files

| File | Contents |
| --- | --- |
| `app.rs` | `IcedApp` state, `Message`, `update`, subscriptions, keyboard shortcuts, title-bar theming, start-with-Windows |
| `view.rs` | Main window: menus, toolbar, sidebar, list, details pane, status bar, menu popups, shared button styles |
| `dialogs.rs` | Add URL, Batch, Options, Remove, Download window (properties), Download complete, About |
| `format.rs` | Sizes, speeds, times, file categories from extensions, link detection |
| `prefs.rs` | `UiPrefs` (saved to `ui.json`) and the list `Column`s |
| `theme.rs` | `ThemeMode` (System, Classic light, Dark), `Accent`, `Palette` |

## How state flows

- `update` handles one `Message` and returns a `Task`. The public `update` wraps
  `update_inner` so that any theme change also re-themes the native title bar.
- Per-row "Added" and "Last try" times are tracked in the UI (`RowMeta`) while the app
  runs; the engine snapshot doesn't carry them.
- A download appearing after startup opens the download window, if that option is on.
  A download finishing opens "Download complete", if that option is on.

## Look and colour

- Text is small (about 11–12 px) and rows are 22 px, close to classic Windows apps.
- Icons come from Windows' *Segoe MDL2 Assets* font (`view::icon`). No third-party
  icon images are used.
- Colour roles:
  - The **accent** (green by default, chosen in Options › Appearance) is used only for
    download progress: progress bars, the "Downloading" status and the transfer rate.
  - Selection, hover, buttons and icons use neutral greys (`Palette::neutrals`).
  - Finished downloads are grey.
- `Palette::iced_theme` builds Iced's theme from the palette, so checkboxes, dropdowns
  and scrollbars match.
- **System** theme reads Windows' `AppsUseLightTheme` every ~5 s. The title bar follows
  through `DwmSetWindowAttribute(DWMWA_USE_IMMERSIVE_DARK_MODE)`.

## System tray

`tray.rs` adds a tray icon (tooltip shows the live speed) with Show, Add URL, Resume all,
Pause all and Exit. Closing the window hides it to the tray while downloads continue
(Options › General: "Keep running in the system tray", default on; "Start minimized
to the tray"). The window is created with `exit_on_close_request: false` in
`main.rs`, and `IcedApp` handles `window::close_requests()`. Exit (menu or tray) saves
torrent fast-resume data first. Release builds use the Windows GUI subsystem, so no
console window opens.

## Saved preferences (`ui.json`)

Theme, accent, visible columns, sort column and direction, category and details panes,
category subfolders, download window on start, download window details, "Download
complete" dialog, ask-before-remove, clipboard monitoring, close to tray and start
minimized. Start-with-Windows is a
value under `HKCU\…\Run`, not in `ui.json`.

## Shortcuts

| Keys | Action |
| --- | --- |
| Ctrl+N / Ctrl+B | Add URL / Batch |
| Ctrl+F | Search |
| Ctrl+A | Select all visible rows |
| Ctrl/Shift + click | Multi-select |
| Double-click, Enter | Download window |
| Ctrl+R / Ctrl+P | Resume / pause selected |
| Del | Remove selected |
| Ctrl+O | Options |
| Esc | Close menu or dialog |

## Adding UI

- New user-facing settings belong in **Options**, not in the View menu. The View menu
  only holds panes and columns.
- Use the style helpers in `view.rs` (`flat_button`, `primary_button`,
  `secondary_button`, `input_style`, `panel`) so new widgets follow the theme.
- Don't use the accent colour for anything other than download progress.

## Automation, statistics, export

- **Run a program when a download finishes** (Options › Notifications): `%f` file path,
  `%n` file name, `%u` address. Runs once per download, torrents included (not again for
  torrents that were already finished when the app started).
- **Watched folder** (Options › Torrent): `.torrent` files dropped there are copied into
  the app's `torrents/watched/` folder and added; the original becomes `.torrent.added`.
- **Statistics** (Help menu): web bytes and finished downloads this session and all time
  (`stats.json`), torrent totals, and the list's state.
- **Export / import** (File menu): the download list (imported ones wait, already-listed
  addresses are skipped) and all settings in one JSON file (passwords stay in the keychain).

## Web interface

Options › Web interface (off by default) starts `WebUiServiceImpl`, a small HTTP server on
Tokio (no web framework). The page (`services/impl/web_ui_page.html`, built into the
binary) lists downloads, refreshes every 1.5 s, and can add a link or magnet, pause,
resume, remove (the file is kept), pause all and resume all.

- It listens on 127.0.0.1 unless "Allow other devices on my network" is on (then all
  interfaces). The port defaults to 8780.
- Every request needs HTTP Basic sign-in. The password (8+ characters) is in the OS
  keychain (`SECRET_WEB_UI`) and compared in constant time; without one the server
  doesn't start.
- Commands are POSTs that must carry `X-IDR-Request: 1`, which other sites' pages can't
  send without a CORS preflight (never answered). The Host header must be an IP address
  or `localhost`, which stops DNS rebinding; open it by IP address.
- Request headers are capped at 16 KB and bodies at 64 KB. There is no HTTPS: use it on
  networks you trust.
- API: `GET /api/downloads`, `POST /api/add` (`{"url": …}`), `/api/pause/{id}`,
  `/api/resume/{id}`, `/api/remove/{id}`, `/api/pause-all`, `/api/resume-all`.

## Plugins window

Help › Plugins… (`Dialog::Plugins`) lists everything that can be added: the browser extension for
each browser, the ready search plugins (`READY_PLUGINS`) and any others installed, and the
helper programs (`HelperTool`: yt-dlp, FFmpeg, 7-Zip, Deno). 7-Zip is unpacked into
`%APPDATA%\RIDE\tools\7zip`, not installed. **Install all** gets the search plugins and helper programs; each browser needs its
guided steps (see [extension.md](../browser/extension.md#installing-it-from-the-app)).

- An installed plugin has **Install again** (a fresh copy; your settings stay) and **Remove**.
- **Plugins from other people**: paste the link to a plugin file, or pick a file.
- The list is also read from the repository's
  [`index.json`](search-plugins/index.json) on the `main` branch each time the window opens, so a
  plugin added there can be installed without a new version of RIDE. Offline, the plugins that
  come with the app are shown.

To add a plugin to the list: put its file in `docs/desktop/search-plugins/` and a line in
`index.json` with `id`, `about` ("Name: what it finds") and `file`. For somebody else's plugin
add `by`; `file` can then be a full https address. To ship it inside the app too, add it to
`READY_PLUGINS` (a test compares the two lists). Only sites that share files legally are listed.

## Update check

At start (Options › General, on by default) and from Help › Check for updates, the app
asks GitHub for the project's releases (`UpdateServiceImpl`) and picks the highest version.
Pre-releases count, because every 0.x version is published as one. Drafts and tags that
aren't version numbers are ignored, and "no release yet" (404) counts as up to date. When a newer version exists, the status bar says so and Help › Download
version X opens the release page. Nothing is downloaded or installed automatically.

## Bottom panel and sidebar

The panel under the list has framed tabs with icons along its bottom edge, like a torrent
client:

- Torrent selected: General (details and the pieces map), Trackers, Peers (add / ban),
  HTTP Sources (the torrent's web seeds, read through `idr_torrent_web_seeds`) and Content
  (files and priorities). Refreshed about once a second.
- File selected: General, Connections and HTTP Sources (the address and any mirrors).
- Speed (right-hand side, always available): a live graph of the last five minutes, one
  sample a second: all downloads, plus the selected download as a second line
  (`ui/speed_graph.rs`, drawn on an Iced canvas).

Sidebar: Torrents and Seeding are part of the All Downloads tree (no separate Protocol or
Activity sections).

## Site grabber

Tasks › Site grabber… (`GrabberServiceImpl`): a start page, how many levels of links to follow
(0–3) and file types. Pages on the same host are read (up to 300, HTML only, redirects
off the site are ignored); links to the chosen file types are listed with check boxes,
even on other servers. Download adds the ticked files waiting (Resume all starts them).

## Preview

File › Preview (play while downloading): opens the file in the default player. A finished
file opens as is; otherwise a hard link "Preview - <name>" to the partly written file is
made next to it (no copy) and removed when the download finishes. Only the part
downloaded so far plays. Torrents: use Download in order and open the file instead.

## Stream subtitles

HLS master playlists (`#EXT-X-MEDIA TYPE=SUBTITLES`) and DASH text tracks (one WebVTT or
TTML file) are saved next to the video as `<name>.<language>.vtt` (or `.ttml`) after it
finishes. HLS WebVTT segments are joined into one file. A failed subtitle never fails
the video.

## Tags

Select one or more rows (files or torrents), then File › Tags… or right-click › Tags….
Tags are typed comma-separated; the dialog also offers existing tags as toggle buttons.
With several rows selected, the field starts with the tags they all share, and Save
gives every selected row exactly the typed tags. Tags in use appear under TAGS in the
sidebar with counts; clicking one filters the list (on top of the search box), and
clicking any other sidebar entry clears the tag filter.

## RSS feeds

Options › RSS: feeds checked every N minutes (minimum 5). Each feed has a rule: title
must contain all of these words / none of those. A matching item's magnet link,
enclosure or link is added like any download. A feed without words only downloads
items that appear after it was added. Handled item ids are kept in `rss_seen.json`.

## Options layout, batch patterns, torrent categories, activity filters

- Options lists its tabs down the left side (they no longer fit in one row).
- Batch download: a link with a numbered range is expanded, IDM style: `file[1-20].zip`,
  `img[08-12].jpg` (keeps the zero padding), `part[a-f].rar` (`format::expand_pattern`, up to 10 000).
- Torrent categories (right-click › Category (save folder)…): a name and a folder, kept in
  `TorrentSettings.categories`; which download has which category is the `categories` table
  (`CategoryItem`). Picking one can move a torrent's files to the category folder. The
  sidebar's CATEGORIES section filters the list.
- Sidebar filters like a torrent client: Seeding (finished torrents), Active (moving data),
  Inactive (unfinished, not moving).
- Options › Torrent › Anonymous mode hides the client name and version from peers and trackers.

## Main tabs: Downloads, Link Grabber, Search

Tabs above the main area switch between the download list, the Link Grabber and torrent
search (the last two used to be separate windows).

- **Link Grabber** (Tasks › Link grabber, Ctrl+L): paste links (numbered ranges are expanded) or
  Import a `.crawljob` / link list; Check links probes each one (name, size, online / offline, 8
  at a time) and groups them into packages (`Movie.part1.rar` and `part2` → `Movie`). Start
  or Add (later) puts the ticked files that the type buttons (All, Video, …) show into `<Save to>\<package>` and tags them with the package.
- **Rules** (Options › Link grabber, saved right away): packagizer rules (`*.iso` → a folder), link
  filter patterns (left out), archive extraction, Click'n'Load, keep awake, reconnect command.
- **Extraction**: after a download, the first file of an archive (zip, rar, 7z, tar, multi-part)
  is extracted with 7-Zip (found automatically or set in Options), trying no password and then the
  saved ones; without 7-Zip only .zip works. Optionally into a folder and deleting all parts.
- **Click'n'Load**: listens on 127.0.0.1:9666 (`/jdcheck.js`, `/flash/add`, `/flash/addcrypted2` with
  AES-128-CBC, key from the page's `jk` function). Links go to the Link Grabber for the user to confirm.
- **Watched folder** (Options › Torrent) also takes `.crawljob` link lists.
- **Keep awake**: while something downloads, Windows is asked not to sleep
  (`SetThreadExecutionState`).
- **Reconnect now** (Downloads menu) runs the configured command (for a new IP from the router).

## Video sites (YouTube, Vimeo, TikTok, …) and playlists

Links to pages on video sites (`VideoSiteServiceImpl::is_video_page`: YouTube, Vimeo,
Dailymotion, Twitch, TikTok, Instagram, X, Facebook, Reddit, SoundCloud, Bilibili, Bandcamp,
Rumble, Odysee, Streamable, archive.org item pages) are downloaded with **yt-dlp**, an
open-source downloader for those sites. FFmpeg joins picture and sound. How a download runs
(`run_video_site` in `download_service_impl.rs`; arguments and output in
`video_site_service_impl.rs`):

1. A missing yt-dlp or FFmpeg is downloaded first; the list says so.
2. The best resolution is chosen, up to the video's own limit or the one in Options › Advanced ›
   Highest resolution. At equal resolution MP4 takes H.264 and AAC, which every player opens. Above 1080p YouTube has no
   H.264, so those files hold VP9 or AV1 and need a player that knows them.
3. The title and full size are shown before the first byte. If a file or another download has
   the name already, the new one becomes "Title (2)"; with "Overwrite the old file" the old
   one is replaced once the new one is complete.
4. A dropped connection or expired address is tried again, up to 3 runs. For other errors the
   app's own yt-dlp is replaced when it is more than a day old, then the video is tried again.

Pause stops yt-dlp; Resume continues its partial files, also after a restart. The proxy, site
rules, IP version and speed limit (as set when the video starts) apply. Several videos at once
each get the full speed limit. yt-dlp doesn't get the custom user agent.

A playlist added with Add URL stops with a message that points to the Link Grabber.

Each video row in the Link Grabber has its own **format** (MP4, MKV, WebM, or only the sound as
M4A, MP3 or Opus) and **quality** (up to the video's best, when the site says), and **Apply to all
videos** copies that row's choice to the others. They start with the values from Options. The
choice is saved per download (table `video_choices`).

On a page of any other site, yt-dlp is asked when the page has a player but no video or sound
address in it, or nothing except pictures. Streams with copy protection (DRM) can't be saved.

In the Link Grabber, a video page or a **playlist / channel** link expands into one row per
video (`--flat-playlist`), grouped as a package named after the playlist.

yt-dlp is found in the app's `tools` folder, the WinGet links folder, the usual Unix places
or PATH. Options › Link grabber › **Get yt-dlp** downloads the official release from its
GitHub page into `%APPDATA%\RIDE\tools\`.

## Links copied from a browser

A link that works in the browser can fail elsewhere: the site checks the page it came from
(Referer) or its cookies, or the link is signed and expires. The engine handles it this way:

- The extension sends the page and the site's cookies with the link. They are saved per
  download (table `request_headers`) and sent on every request, resume and restart.
- Add URL has an optional **From page** box for pasted links.
- When a site refuses a link (401/403) and no page is known, the probe asks once more with
  the site's own address as the Referer, which is what most hotlink checks accept.
- Cookies the site sets on the way (redirects, token pages) are kept for that download.
- A web page where a file was expected (for example `.rar`) stops the download with "the
  site sent a web page instead of the file" rather than saving the page; refused and expired
  links say so. Download such links again from the browser with the extension.

## Download list menu, Options › Advanced

File menu (and the row's right-click menu): **Open address in browser**, **Rename…**
(stopped downloads; renames the file and its partial), **Edit address…** (a refreshed link
for the same file; the downloaded part is kept), **Extract now** (finished archives),
**Force start** (ignores the download limit), **Stop after this download** (nothing new
starts after it finishes) and **Skip** (Resume all leaves it alone).

Options › Advanced: most downloads from one site at once, minimum free disk space (a
download doesn't start below it), give finished files the server's date, resume unfinished
downloads on start, remove finished downloads from the list, silent mode (no windows or
sounds), Link Grabber auto-start after N seconds (with a countdown and Cancel; links
already in the list are shown unticked), address rewrite and file name rules (regular
expressions), deep extraction (archives inside archives), files to leave out when
extracting, an extraction folder, deleting the package's .nfo / .sfv files, and FFmpeg.

## FFmpeg

FFmpeg joins video and audio (yt-dlp, DASH) and turns streams into .mp4. The app uses, in
order: the path set in Options › Advanced, the copy next to `ride.exe` (shipped with the
libtorrent DLLs, see [building.md](building.md)), the one **Get FFmpeg** saved in
`%APPDATA%\RIDE\tools\`, the WinGet install, then PATH. Get FFmpeg
downloads an official build (gyan.dev on Windows, ffmpeg.martin-riedl.de on macOS, the johnvansickle.com
static build on Linux) and puts it next to `ride.exe` when that folder is writable.

## Queue order, comments, reset, backups, notifications

- File menu: **Move up / down / to top / to bottom** change the queue order (saved in
  `order.json`); the list's Added column sorts by it, and the queue starts downloads in that
  order within each priority. **Comment…** stores a note per download (`comments` table) that
  the search box also matches. **Reset (start over)** deletes the file and partial data.
- Downloads menu: **Remove finished downloads whose files are gone**.
- Options › Advanced:
  - desktop notifications when a download is added, finishes or fails (Windows toast through
    PowerShell, macOS Notification Center, `notify-send`); off in silent mode;
  - don't start downloads on battery below N %;
  - ask before quitting while files download;
  - back up the list every N minutes into `backups\` (SQLite `VACUUM INTO`, 5 copies kept), or
    Back up now;
  - connect timeout and the longest pause between pieces of data (there is no whole-request
    limit, so big files aren't cut off); IPv4 / IPv6 only;
  - video sites: MP4 / MKV / WebM or audio only (M4A / MP3 / Opus), and the highest resolution;
  - Link Grabber: one package per site; archive passwords found in pasted text ("Password: …")
    are saved to the extraction passwords;
  - extraction: overwrite / keep the old file / keep both, and low priority;
  - folder macros: `%server%`, `%date%`, `%year%`, `%month%`, `%day%`, `%content_type%`;
  - logs older than N days are deleted at start; detailed (debug) logs on request.
- The web interface also sends a Content-Security-Policy header.

## Archive tools, MP3, newer versions, portable copy, recent folders

- File menu: **Show archive contents** (7-Zip `l`, also for archives still downloading when the
  format allows), **Convert to MP3** (FFmpeg, bitrate in Options › Advanced), **Check for a
  newer version** (compares the server's size and date with the file).
- Tasks › **Create portable version…** copies the program, its DLLs, FFmpeg and yt-dlp into a
  folder with `portable.txt`; a copy with that file keeps settings and the list in `.\data`
  (`Config::portable_dir`). The current settings are copied over.
- Add URL and Link Grabber: **Recent** lists the last 10 folders (`ui.json`).
- Link Grabber: links with the same name and size from different sites become one download
  with the others as mirrors. Link filter patterns starting with `!` are exceptions.
- Options › Advanced: start up to N more downloads while the total speed is below a limit;
  reconnect (the reconnect command) when a server answers 429 / 503, then retry (at most every
  5 minutes); silent mode while the window is hidden; ask for the password when no saved one
  opens an archive (the answer is saved and extraction runs again).

## Batch naming, zoom, shortcuts, languages, site and crawler rules, UPnP, remote

- Add Batch Download: **Name** with a prefix, a suffix (before the extension), numbering
  (01, 02… padded to the count) and "keep the original name"; the dialog shows the first
  name (`format::batch_name`).
- View › **Zoom in / out / Actual size** (Ctrl + = / - / 0): Iced's window scale factor,
  saved in `ui.json`.
- Options › Advanced:
  - **Keyboard shortcuts**: Ctrl + letter per action (`SHORTCUT_ACTIONS`);
  - **Hide menu items**: labels separated by commas;
  - **Language**: `lang\<code>.json` maps English text to the translation (menus and Options
    tabs now; more screens as they adopt `i18n::tr`). **Export language template** writes
    every text shown so far to `lang\template.json`. Changes apply after a restart;
  - **Site rules**: a user agent and a proxy (`http://…`, `socks5://…`, or `direct`) per site
    (`NetworkServiceImpl::for_url`);
  - **Crawler rules**: matching links are left out, or their page is opened and the linked
    files (optionally only some types) are taken instead;
  - **Site grabber projects**: Site grabber › Save as project scans again every 24 h and adds
    files not in the list yet;
  - **UPnP reconnect**: `upnp` as the reconnect command asks the router (SSDP, then SOAP
    ForceTermination / RequestConnection); **Find router** checks it is reachable.
- Packagizer rules can be limited to one site and rename files with `{name}`, `{ext}`,
  `{host}`, `{date}`.
- Tasks › **Open another computer's RIDE…** opens its web interface (default port when none
  is given).

## Languages, site icons, PAC

- Languages ship inside the app (`core/src/ui/lang/<code>.json`, embedded with `include_str!`):
  Hindi, Kannada, Tamil, Telugu, Malayalam, Marathi, Bengali, Gujarati, Punjabi, Odia,
  Spanish, French, German, Portuguese, Italian, Russian, Chinese, Japanese, Korean, Turkish,
  Indonesian, Arabic and Urdu. A file with the same code in
  `%APPDATA%\RIDE\lang\` overrides the built-in one; other codes appear in
  Options › Advanced › Language automatically. Export language template writes every string
  (`ui/lang_strings.txt`, regenerated by scanning `tr("…")`) for new translations.
- Translated text uses advanced shaping (complex scripts, font fallback); script fonts load from
  the host OS font folders across Windows (Nirmala UI, Segoe UI, Tahoma, Microsoft YaHei,
  Yu Gothic, Malgun Gothic), macOS (Geeza Pro, PingFang SC, Hiragino Sans, Apple SD Gothic Neo,
  Kohinoor / Noto Sans families) and Linux (Noto Sans script/Arabic/CJK families). Toolbar
  buttons size to their labels and column headers clip instead of wrapping when a translation is
  active. Right-to-left (RTL) layout mirrors rows, sidebars, tabs, tables and alignment for
  Arabic and Urdu.
- Site icons: each site's own `/favicon.ico` (no third-party icon service), cached in `icons\`;
  Options › Advanced turns them off.
- Proxy script (PAC): Options › Advanced; on Windows WinHTTP evaluates the script (or WPAD with
  `auto`) for each download. Site rules come first.

## Extraction progress and Abort

7-Zip runs with `-bsp1`; its percentage shows in the status bar ("Extracting name: 42%").
Downloads › **Abort extraction** kills the running 7-Zip (files already extracted stay).

## Offline copy of a site

Site grabber › **Save pages offline…** saves the site's pages (same host, the scan depth, up to
300 pages) into a chosen folder: folders become `index.html`, names without an extension get
`.html`, and links between saved pages point at the local copies (`save_offline`).
