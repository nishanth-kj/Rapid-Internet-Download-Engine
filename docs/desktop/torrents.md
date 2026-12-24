# Torrents (desktop)

Torrents use **libtorrent-rasterbar 2.x** through a small C++ bridge. Rust never sees
libtorrent types; it calls a plain C API.

```text
src/services/impl/queue_service_impl.rs   ── QueueManager: torrents in the normal list
        │
src/services/impl/torrent_service_impl.rs ── TorrentManager: safe Rust wrapper, FFI declarations
        │  extern "C"
cpp/torrent_c_api.{h,cpp}   ── C API; catches every C++ exception
        │
cpp/manager.h               ── TorrentManager / TorrentTask (pimpl, no libtorrent headers)
cpp/torrent_manager.cpp     ── the one lt::session and the torrent handles
```

## Build

`build.rs` compiles `cpp/torrent_manager.cpp` and `cpp/torrent_c_api.cpp` (C++17) with
the same defines as vcpkg's `LibtorrentRasterbar` target, links `torrent-rasterbar.lib`,
and sets `cfg(idr_libtorrent)`. If libtorrent isn't found, that cfg isn't set and
every `TorrentServiceImpl` call reports torrent support as unavailable, instead of the
build failing.

Keep the defines in `build.rs` in step with
`vcpkg_installed/x64-windows/share/LibtorrentRasterbar/LibtorrentRasterbarTargets.cmake`
whenever libtorrent is upgraded. A mismatch breaks the ABI.

## Behaviour

- **Sources:** magnet links, http(s) links to `.torrent` files (fetched into
  `%APPDATA%\RIDE\torrents\` first), and local `.torrent` paths.
- **Session:** created on first use, so no BitTorrent ports open until a torrent is
  added. It listens on 6881 with DHT, LSD, UPnP and NAT-PMP enabled.
- **Start and pause:** torrents are added *without* `auto_managed`, so libtorrent's
  queue never overrides a user's pause. Because libtorrent adds torrents paused by
  default, the bridge clears `paused` explicitly when the download should start.
- **In the list:** `QueueServiceImpl::torrent_snapshots` maps each torrent to a
  `DownloadSnapshot` (`is_torrent`, seeds and peers, speed, size). Seeding counts as
  Completed. Status changes are written to the database.
- **Restart:** saved torrents are re-added from their source; libtorrent re-checks
  existing data.
- **Remove:** can delete the downloaded data (`lt::session::delete_files`).

## Rules

- libtorrent headers appear only in `cpp/torrent_manager.cpp` (and
  `cpp/torrent_metainfo.cpp`). `manager.h` stays free of `lt::` types.
- No hand-written BitTorrent or bencode code. Use libtorrent's parsers.
- Every function in `torrent_c_api.cpp` catches all exceptions. An exception crossing
  into Rust is undefined behaviour.
- The struct layout in `torrent_c_api.h` and `CTorrentSnapshot` in `torrent.rs` must
  match exactly.

## Not done yet

Upload rate and ratio in the UI, fast-resume data, per-file selection, trackers and
peers views, and speed limits. See the stages in the [roadmap](../roadmap.md).

## Queue, proxy, IP filter and per-torrent controls

- **Queue** (Options › Torrent): maximum active downloads, uploads and torrents. With any
  limit set, new and resumed torrents are auto-managed and libtorrent starts them in turn;
  *Force start* runs one outside the queue. A user pause always sticks.
- **Proxy for torrents**: SOCKS5 or HTTP, optional sign-in (password in the OS keychain
  as `torrent-proxy`), optionally for peer connections too.
- **IP filter**: a `.dat` (eMule) or `.p2p` file; listed ranges can't connect.
- **Details › General**: this torrent's download/upload limits, first and last pieces
  first (preview), super seeding, force start, move files to another folder.
- **Details › Peers**: connect to a peer by `address:port`. **Ban** on a peer row blocks that address
  for every torrent (kept in `banned_peers` in the torrent settings, added to the IP
  filter by `idr_torrent_set_banned`; current connections from it are dropped). Banned
  addresses are listed above the peers with a button to unban.

## Search

Torrent › Search torrents… opens `dialog_search`. Sources are Torznab addresses the user
adds (for example from a self-hosted indexer manager); none are built in. They are kept in
`TorrentSettings.search_sources`, with API keys in the OS keychain
(`SECRET_SEARCH_SOURCE`, keyed by the address).

- `SearchServiceImpl::search` asks every enabled source at once (20 s timeout each), reads
  title, link (`magneturl` first, then the enclosure or link), size, seeders and
  leechers, and sorts by seeders. A source that fails shows its own error; the others
  still answer.
- **Download** on a result: a magnet link is added as is. A `.torrent` address is fetched
  without following redirects automatically: a redirect to a magnet link is used, other
  redirects are followed (up to 5), and the answer must look like a torrent file
  (bencoded, with an `info` key, under 10 MB). It is saved to
  `%APPDATA%\RIDE\torrents\search\` and added from there.

### Search plugins (current format)

Search no longer uses Torznab addresses with an API key. The Search tab works like a torrent
client's: a search box, **All categories ▾**, **Only enabled / All plugins / one plugin ▾**,
filters (name text, minimum seeds, size range) and a results table (Name, Size, Seeders,
Leechers, Engine, Published) with Download, Page and Copy per result.

Each site is a **plugin**: a small JSON file read and run by `SearchServiceImpl` in Rust (no
Python or other program). The **+** button in the plugin list opens *Add search plugin*: from
an address or a file. Plugins can be switched off, removed and updated (**Check for
updates** fetches each plugin's `update` address and replaces it when `version` is newer).

Plugin fields: `name`, `url`, `search` (with `{query}`, `{category}`, `{page}` and
`{setting:<name>}`), optional `categories` (inserted as written), `type` (`json` or `html`),
`results` + `fields` (JSON paths; `"MagnetUri|Link"` takes the first one with a value) or
`row` (a pattern with named groups), optional `link` template (`{hash}`, `{name}`),
`version`, `update`, `filter` (true for a site that publishes one plain list: `search` is its
address, without `{query}`, and the app keeps the results whose name has every search word) and `settings` (values the user fills in under the plugin, such as a
Jackett address and API key). Ready plugin files: `docs/desktop/search-plugins/`
(20 of them; the list is in [features.md](../features.md#search-plugins)). None are installed by default; Help ›
Plugins and the Add dialog offer all of them with one click (`READY_PLUGINS`). A plugin whose
settings are still empty (Jackett's or Prowlarr's API key) is left out of "Only enabled" searches. Updating or
reinstalling a plugin keeps the settings the user filled in.
