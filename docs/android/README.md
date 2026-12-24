# Android app

A separate codebase from the desktop app. It shares the same rules for validating
downloads but no code.

## Build

Needs:

- `VCPKG_ROOT`;
- `ANDROID_NDK_HOME` pointing at NDK 27.0.12077973;
- JDK 17–21 (Gradle 8.9 rejects newer JDKs);
- `android/local.properties` with `sdk.dir=C:/…` (forward slashes; it's gitignored, so
  recreate it on a new machine).

```bash
vcpkg install curl:arm64-android --classic --overlay-triplets=android/vcpkg-triplets   # once
cd android
./gradlew assembleDebug      # or assembleRelease
```

The APK is written to `android/app/build/outputs/apk/`.

## Layout

| Path | Role |
| --- | --- |
| `app/src/main/cpp/native-lib.cpp` | HTTP engine: HEAD probe, ranged GET workers, reassembly, JSON status over JNI |
| `app/src/main/java/.../MainActivity.java` | UI; handles `magnet:` and `idr:` intents |
| `app/src/main/java/.../TorrentEngine.java` | Torrents through libtorrent4j |
| `app/build.gradle` | Chainloads vcpkg's toolchain through the NDK so `find_package(CURL)` works |
| `vcpkg-triplets/arm64-android.cmake` | Overlay triplet at API 24 |

## Rules

- Keep the triplet at **API 24** (matches `minSdk 24`). The stock API-28 triplet fails
  to link with fortify symbol errors.
- Only `arm64-v8a` is built. Add an ABI to `abiFilters` only after its triplet is shown
  to cross-compile curl.
- Validate ranged responses (206 and the exact `Content-Range`) before writing, and
  check segments before publishing the output.
- An APK that builds isn't tested. Verify downloads on a physical arm64 device.

## Settings, sharing and notifications

- **Settings** (menu › Settings, `SettingsActivity` + `AppSettings`): connections per
  download, rename on duplicate names, Wi-Fi only, offer copied links, progress and
  "finished" notifications.
- **Speed limit** (Settings › Downloads): one budget in KB/s shared by every connection of
  every normal download (`Throttle` in the native write callback, set through
  `NativeEngine.setSpeedLimit`). Applied at start (`App`) and when Settings closes. HLS
  streams aren't limited yet.
- **Theme** (Settings › Appearance): follow the system, light or dark
  (`AppCompatDelegate`; dark colours in `res/values-night/colors.xml`).
- **App lock** (Settings › Privacy): fingerprint, face or the screen lock
  (`androidx.biometric`) when the app starts and whenever it returns from the background.
  It can only be turned on when the phone has a screen lock. While it is on, screens use
  `FLAG_SECURE`, so the list isn't shown in recent apps.
- **Adding downloads from other apps:** Share a link (`ACTION_SEND` text), or open web
  files (video, audio, `application/*`) with the app; magnet and `.torrent` as before.
- **Notifications** (`DownloadService`): live count, speed and progress with
  Pause all / Resume all, plus a notification when a download finishes. The service
  reads the native engine through `NativeEngine` (static JNI functions).

## Torrent and battery settings

Settings › Torrents: DHT, local peer discovery, UPnP/NAT-PMP, random port, download /
upload limits, maximum connections, sequential download by default, keep sharing after
downloading (off = pause each torrent when it finishes). `TorrentEngine.configure()`
applies them to the running session when Settings closes and at service start.
Settings › Battery: pause all downloads on `ACTION_BATTERY_LOW` (on by default), with a
notification to resume.
## Built-in browser

- **Media finder:** requests for video/audio files (by extension or `Accept`) are listed
  under the **Media (N)** button for the current page. Streams (`.m3u8`/`.mpd`) are
  listed too and download through `HlsEngine`.
- **Ad blocker** (Settings › Browser, on by default): requests to a short list of
  well-known ad/tracking domains (`BrowserGuard`) get an empty response.
- **Desktop site** (Settings › Browser): desktop user agent and wide viewport.

## Video streams (HLS)

`HlsEngine` downloads `.m3u8` links (shared, opened, or picked from the browser's Media
list): best variant of a master playlist, `#EXT-X-MAP` init section, segments fetched 4
at a time (3 tries each) and written in order to `<name>.ts`. When the picture and sound are
separate playlists, both are fetched and joined. `HlsPlaylist` (plain Java, unit tested) reads the
playlists. Pause stops it; resume starts over. Streams
appear in the list (ids above 200000) and in the notification.

## YouTube

`YoutubeHelper.resolve()` turns a video page into a stream playlist each time the download starts,
because those addresses expire; `HlsEngine` then downloads it. YouTube changes often, so this
is the first place to look when only YouTube fails.

## Link Grabber

- `LinkGrabberDialog`: paste links, a page address or any text; live results, type chips, sorting.
- `PageGrabber` reads pages and their frames and asks each link for its name and size.
- `LinkFinder` finds the links in text and HTML. It is a port of the desktop's
  `core/src/utils/page_links.rs`: change both together.

## Direct downloads

`DirectFetch` handles links that need the page's address or cookies. It checks the exact
`Content-Range`, and keeps the file's ETag in `<name>.part.tag` so a file that changed on the server
starts over instead of being joined to the old part.

## Unit tests

`./gradlew testDebugUnitTest` runs the plain Java tests in `app/src/test/`; no phone is needed.

## Backup, auto-remove, Quick Settings tile

- **Back up / Restore** (menu): settings and the download list as one JSON file
  (Storage Access Framework). Restoring applies the settings and re-adds unfinished
  downloads that aren't in the list.
- **Remove finished downloads after N days** (Settings › Finished downloads): uses the
  `finished_at` column (database version 2); files are kept.
- **Quick Settings tile** "Downloads": pauses everything when something is running,
  otherwise resumes all.

## Streams, scheduler, RSS, tabs, floating window

- **DASH** (`.mpd`): `DashManifest` (plain Java, tested on the desktop) picks the best video
  and audio track; `HlsEngine.runDash` downloads both and joins them with `MediaMuxer`. If
  joining fails, `<name>.video.mp4` and `<name>.audio.m4a` are kept. DRM and live streams are refused.
- **Scheduler** (Settings › Scheduler): `SchedulerReceiver` resumes everything at the start time
  and pauses at the stop time, daily (inexact alarms, re-armed after a restart).
- **RSS feeds** (Settings › RSS feeds): `RssReceiver` checks about every 30 minutes and downloads
  new items whose title has all the feed's words; items present when a feed is added are
  only remembered. Uses `NativeEngine.startDownload` (no activity needed).
- **Checksum**: tapping a finished file offers Verify checksum (MD5 / SHA-1 / SHA-256 by length,
  or show the SHA-256).
- **Move finished files** (Settings › Finished downloads, Android 10+): into
  `Download/RIDE` through MediaStore; Open still works (the new location is
  remembered). Also available per file from the tap menu.
- **Browser tabs**: the number button next to Go lists tabs, opens a new one or closes the current one.
- **Floating window** (Settings › Floating window): a draggable bubble over other apps with the
  active count and speed (needs "Display over other apps").

## Queue, retry, storage, torrent and browser options

- Settings › Downloads: downloads at once (others are paused and resumed in turn by
  `DownloadService.manageQueue`), retry failed downloads (3 times, 15 s apart), keep the phone
  awake while downloading (partial wake lock), save on the memory card when one is present.
- Settings › Torrents: µTP, anonymous mode, encryption (prefer / require / off). Tapping a torrent
  offers Add a tracker.
- Browser: the tabs button also has private tabs (no cache, form data or history; wiped when
  closed; cookies are shared with other tabs), bookmarks, and Add to home screen (opens the page
  in the built-in browser). Text that isn't an address is searched with the engine chosen in
  Settings › Browser.
- HLS streams encrypted with AES-128 are decrypted (key from the playlist, IV from the playlist
  or the sequence number). Other encryption (DRM) is still refused.
- Tapping a finished .zip offers Extract here (paths that would leave the folder are skipped).
- Menu › Export download links shares every address in the list as text.

## Comments, order, newer version, battery

- Row menu: **Comment…** (saved in the app's `downloads.db`, `comment` column; the search box
  matches it), **Move up / Move down** (saved order, `position` column; applies to the default
  sort), **Check for a newer version** (HEAD request; compares size and date with the file).
- Main menu: **Remove finished whose files are gone**.
- Settings › **Don't start below battery**: while not charging, no new downloads start under
  that percentage (the existing low-battery pause still works).
- `downloads.db` is version 3; the upgrade adds the two columns.

## Network settings and browser downloads

- Settings: **Proxy** (`http://host:port` or `socks5://host:port`), **User agent**, **Connection
  timeout**, **Extra request headers** (`Name: value | Other: value`), **Keep Wi-Fi on while
  downloading** (Wi-Fi lock with the wake lock), **Don't offer copied links for** (file types).
- The native engine applies them to every request (`ApplyNetOptions` in `native-lib.cpp`,
  `NativeEngine.setNetworkOptions`, set with the speed limit in `App.applySpeedLimit`).
- Downloads started from the in-app browser send the page they came from (Referer) and the
  site's cookies (`NativeEngine.setRequestHeaders`, kept in memory only).

## Restart links that can't resume

The engine reports `resumable` (the server accepted ranges) for each download. When such a
download fails and Settings › **Restart links that can't resume** is on (default), the service
starts it over from 0 once (`NativeEngine.restart`) instead of only retrying.
