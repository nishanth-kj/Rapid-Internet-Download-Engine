# Features

Everything RIDE can do, by product. Names in **bold** are the labels in the app.
How each part works is in [desktop/ui.md](desktop/ui.md), [desktop/torrents.md](desktop/torrents.md),
[android/README.md](android/README.md) and [browser/extension.md](browser/extension.md).

When you add, rename or remove a feature, update this list in the same change.

- [Desktop app](#desktop-app)
- [Plugins and helper tools](#plugins-and-helper-tools)
- [Browser extension](#browser-extension)
- [Android app](#android-app)
- [Website](#website)
- [Not supported](#not-supported)

## Desktop app

Windows, macOS and Linux.

### Adding downloads

| Feature | Where |
| --- | --- |
| Web address, magnet link or `.torrent`, with an optional page it came from | Tasks › **Add new download…** (Ctrl+N) |
| Many links at once, numbered ranges (`file[1-20].zip`), prefix, suffix and numbering for names | Tasks › **Add batch download…** (Ctrl+B) |
| Links from the clipboard, or an offer whenever you copy one | Tasks › **Add links from clipboard**; Options › General |
| Links from the browser | [Browser extension](#browser-extension) |
| Links from websites' Click'n'Load buttons | Options › Link grabber |
| `.torrent` and `.crawljob` files dropped in a watched folder | Options › Torrent |
| New items from RSS feeds, with words to require or leave out | Options › RSS |
| A saved list or settings from another copy | File › **Import download list… / Import settings…** |

### Link Grabber (Ctrl+L)

- Paste links, a web page address, or any text with links in it; or import a link list.
- Buttons for each file type found: show, tick and download only those.
- Reads a page's links, media, players and frames to find the files on it.
- Checks each link: name, size, online or offline.
- Expands playlists and channels into one row per video.
- Groups the parts of one archive into a package with its own folder.
- Joins the same file from several sites into one download with mirrors.
- Rules (Options › Link grabber and Advanced): folders by file name, links to leave out,
  address rewriting, crawler rules, start by itself after a delay.

### Site grabber

- Follows a site's links 0 to 3 levels deep and lists files of the types you choose.
- **Save pages offline…** keeps a browsable copy of the pages.
- **Save as project** scans again every 24 hours and adds new files.

### Downloading

- Several connections per file, with resume after a pause, an error or a restart.
- The server's answer and the final size are checked before a file counts as finished.
- Mirrors, retries, timeouts, and links that need a referring page or cookies.
- Video streams: HLS (`.m3u8`) and DASH (`.mpd`), with subtitles.
- Video sites such as YouTube, Vimeo and TikTok through yt-dlp: format, highest
  resolution, audio only, subtitles, playlists. In the Link Grabber each video has its own
  format and quality, and one choice can be applied to all.
- **Preview (play while downloading)**.
- **Edit address…** swaps in a fresh link and keeps the downloaded part.
- **Check for a newer version** compares a finished file with the server's.

### Queue, speed and schedule

- Limits on simultaneous downloads, connections per download, per server and per site.
- Priorities, **Move up / down / to top / to bottom**, **Force start**,
  **Stop after this download**, **Skip**.
- Speed modes, a custom limit, a limit per download, a different speed at set times, and
  a download quota.
- Scheduler: start and stop times, days, and an action when everything is finished.
- Doesn't start downloads when the battery or free disk space is low; keeps the computer
  awake while downloading.
- **Reconnect now (new IP)** with your own command or the router's UPnP.

### Torrents

- Magnet links, `.torrent` files and links to them.
- Choose files and their priorities; download in order; first and last pieces first.
- Trackers, peers (add or ban), web seeds and a map of the pieces.
- **Create torrent…**, **Force recheck**, **Force reannounce**, **Super seeding**.
- Categories with their own folders; moving a torrent's files.
- DHT, local discovery, peer exchange, UPnP and NAT-PMP, encryption, anonymous mode,
  proxy, IP filter, queue limits, speed limits, and stopping at a ratio or after a time.
- **Search torrents…** through [search plugins](#search-plugins).

### Finished files

- Archive extraction (zip, rar, 7z, tar, multi-part) with saved passwords, archives inside
  archives, and removal of the archive afterwards. Types other than `.zip` need 7-Zip,
  which the Plugins window can get.
- **Show archive contents**, **Test archive**, **Extract now**, **Abort extraction**.
- **Convert to MP3**, and streams converted to `.mp4`, with FFmpeg.
- Folders per category, folder names with the date or server, moving finished files.
- Virus scan, sounds, notifications, and running a program of your choice.

### Organising

- Sidebar filters by type, status, tag and torrent category; search box; sortable columns.
- **Tags…**, **Comment…**, **Rename…**, **Copy address**, **Open address in browser**.
- **Statistics…** for this session and all time; a live speed graph.
- List backups, list and settings export, **Remove finished downloads whose files are gone**.

### Network and accounts

- HTTP and SOCKS5 proxy, a proxy script (PAC, Windows), and a proxy or user agent per site.
- Site logins, kept in the system keychain. IPv4 or IPv6 only.
- **Web interface**: control downloads from a phone or another computer, with a password.
- **Open another computer's RIDE…**.

### The app itself

- System, light and dark themes, progress colours, zoom, row height, movable shortcuts.
- 24 languages, English included, with right-to-left layout for Arabic and Urdu.
- System tray, start at sign-in, start minimized, silent mode.
- **Check for updates**, by hand, at start or every few hours. It tells you about a newer
  version and opens its page; it doesn't install it.
- **Create portable version…** makes a copy that keeps its data in its own folder.

## Plugins and helper tools

Help › **Plugins…** lists all of these with their state and a button to install or get each one.
**Install all** gets every search plugin and helper tool. Browsers don't let other programs add
extensions, so those are guided steps.

| Kind | Items |
| --- | --- |
| Browser extension | Chrome, Edge, Brave, Opera, Firefox (Safari needs Xcode) |
| Search plugins | [20 plugins](#search-plugins) |
| Helper tools | yt-dlp (video sites), FFmpeg (joins and converts video), 7-Zip (archives), Deno (more qualities on YouTube) |

### Search plugins

| Plugin | What it finds |
| --- | --- |
| Internet Archive | Free films, music, books and software |
| FOSS Torrents | Free programs, games and operating systems |
| LinuxTracker | Linux systems of every kind |
| torrents-csv | An open index of torrents |
| Kiwix | Wikipedia and other sites to read offline |
| Academic Torrents | Research data, courses and papers |
| WebTorrent | Free films and music to try |
| OpenStreetMap | Maps of the whole world |
| LibreOffice | The office suite, for every system |
| Ubuntu, Debian, Arch Linux, Kali Linux, Rocky Linux, AlmaLinux, Artix Linux, Devuan, Qubes OS | The project's own torrents |
| Jackett, Prowlarr | Whatever your own server is set up to search |

A search plugin is a small JSON file that describes one site. Add your own from an address
or a file; new ones also appear from the project's repository. Install again, switch off, update or remove any of them. Jackett and Prowlarr need the
address and key of your own server before they can search. The format is in
[desktop/torrents.md](desktop/torrents.md#search-plugins-current-format).

## Browser extension

- Right-click menu: **Download with RIDE**, **Download Torrent / Magnet with RIDE**,
  **Download All Media on Page**.
- A download button on videos. On video sites it sends the page, so the app can fetch the
  best quality.
- Popup: add a link, the media found on this page, **Scan links**, **Open Desktop App**.
- Capture of the browser's own downloads and of torrent links, off until you turn it on.
- Capture options: file types, smallest size, sites to leave alone, sites without the video
  button, and **Reset to defaults**.
- Alt+click keeps a download in the browser; Shift+click sends it to the app.
- Sends the page address and the site's cookies along, for links that need them.

## Android app

Android 7 or later, arm64.

### Adding downloads

- Paste a link, share one from another app, or open a magnet or `.torrent`.
- **Link Grabber**: links, a page address or any text; type filters, sorting, names and sizes.
- **Import from text file**, numbered ranges, and an offer when you open the app with a
  copied link.
- **Search torrents**, with public indexes or your own Jackett.
- RSS feeds, checked about every 30 minutes.

### Downloading

- Several connections per file, pause, resume, restart and retries.
- HLS and DASH streams, and YouTube pages.
- Torrents, with trackers, encryption, anonymous mode, limits and download in order.
- Speed limits for everything or one download; downloads at once.
- Scheduler, Wi-Fi only, battery rules, proxy, user agent and extra headers.

### Built-in browser

- Tabs and private tabs, bookmarks, history, find in page, desktop site, page source.
- **Grabber** for the page's links and **Media** for the videos and audio it loads.
- Ad and tracker blocking.

### Files and the app

- Checksum check, zip extraction, moving files to the public Download folder or a memory card.
- Comments, order, rename, new address, check for a newer version, statistics.
- Backup and restore, link export, removing finished downloads after some days.
- Notifications with controls, a Quick Settings tile, a floating speed bubble.
- Light and dark themes, and an app lock with fingerprint, face or screen lock.

## Website

Home, downloads with checksums for every version, documentation, FAQ, licence and privacy pages.

## Not supported

- DRM-protected video.
- Live streams on Android.
- Intel Macs, and Android phones that aren't arm64.
- Installing app updates automatically.
