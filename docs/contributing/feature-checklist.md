# Feature checklist (0.1.2)

What was checked for this release and how. The full list of features is in
[features.md](../features.md); how to run the checks is in [testing.md](testing.md).

- **Automated**: a test covers it.
- **Live**: tried against the real site or program.
- **Seen**: its screen was opened and looked at; its buttons weren't all pressed.
- **Not checked**: nobody has confirmed it in this release.

## Desktop

| Feature | State |
| --- | --- |
| Downloads, resume, ranges, size check, queue, limits | Automated |
| Video sites (yt-dlp): arguments, names, progress, pause, retries, errors | Automated with a stand-in for yt-dlp; the real site with `cargo test --test suite -- --ignored youtube_live` |
| Link Grabber: finding links in pages, types, picking, format and quality per video | Automated |
| Search plugins: the public ones | Automated, live |
| Plugin list from the repository, plugins from other people | Automated; the real list can be read once it is on `main` |
| Search plugins: Jackett and Prowlarr | Automated; not checked against a server |
| Get 7-Zip | Live |
| Check for updates | Automated |
| Browser extension installer | Automated; the last clicks in the browser are the user's |
| Every menu, dialog and Options page | Seen: light and dark, 820×500, 1000×620, 150% zoom, German |
| Arabic and Urdu | Opens without crashing (Arabic); **labels are misplaced** |
| Torrent transfers, RSS, scheduler, web interface, remote | Existing tests only; no full manual pass |
| Windows zip and MSI | Built, unpacked, and `ride.exe --build-info` and FFmpeg run from each; not installed |
| macOS and Linux | Not checked here; CI only |

## Browser extension

| Feature | State |
| --- | --- |
| Popup, options page, capture, video button, menus | Automated (every line) |
| Popup, options and video button in Chromium | Live |
| "Open Desktop App" and the browser's "Open RIDE?" prompt | Not checked in a real browser |
| Firefox, Edge, Brave, Opera, Safari | Same files as Chrome; not opened in each |

## Android

| Feature | State |
| --- | --- |
| Link finder, page grabber, stream playlists, direct download | Automated |
| App screens, real downloads, torrents, notifications | Not checked: needs a phone |

## Website

| Feature | State |
| --- | --- |
| Build, lint, internal links | Checked |
