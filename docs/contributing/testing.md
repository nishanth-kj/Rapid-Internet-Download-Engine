# Testing

A successful build says nothing about whether downloads are correct. Say what you
verified, and what you didn't, in every change.

## Automated

| Product | Command |
| --- | --- |
| Desktop | `cd core && cargo test` (CI also runs `cargo test --release --locked`) |
| Desktop, against real sites | `cargo test --test suite -- --ignored live` (every search plugin, getting 7-Zip) |
| Extension | `node --test core/tests/plugin/*.test.js`, `node --check` on each script, and the drift check in CI |
| Android | `cd android && ./gradlew testDebugUnitTest lintDebug` (needs the NDK, not a phone) |
| Website | `cd site && npm run lint && npm run build` |

## Desktop: manual end-to-end check

Run this after any change under `core/src/services/` or `core/cpp/`:

1. Start a local test server, either `node core/tests/e2e/range_server.js` (port 8765:
   segmented, flaky, small, range-ignoring and 404 files) or one of your own.
2. Run the app with a scratch `APPDATA` (see [building](../desktop/building.md)).
3. Send it URLs: `target\debug\ride.exe "http://127.0.0.1:8765/big.bin"` hands the
   URL to the running instance.
4. Compare SHA-256s against `%TEMP%\idr-e2e-expected.json`. Check pause, resume,
   restart and remove by hand.
5. For torrents, use a legal test torrent (for example an official Linux image), check
   that it reaches Downloading with data on disk, then remove it with its files.
   `IDR_NET_E2E=1 cargo test --ignored ubuntu_torrent_metadata_then_remove` does
   that with the Ubuntu 24.04 desktop `.torrent` (metadata, then pause and delete).

`core/tests/e2e/README.md` still describes the old C++ app; follow the steps above
instead.

## Desktop: every screen

`cargo run --example ui_screens -- <folder> [light|dark] [language] [width] [height] [zoom]` opens
each screen with made-up downloads and saves a picture of it. Look through them after changing
`core/src/ui/`, at least at 820×500 (the smallest window) and in Arabic (right to left). It keeps its
data in `<folder>/data` and can run while RIDE is open.

## Release checklist

### HTTP(S)

- [ ] A normal 200 download matches the expected SHA-256.
- [ ] Ranged downloads get `206` with a matching `Content-Range`.
- [ ] A server that ignores `Range` is never treated as a successful segmented download.
- [ ] Redirects, 401/403, 404, 429 and 5xx are reported as errors, not Complete.
- [ ] Unknown length and chunked responses don't show a false 100%.
- [ ] A truncated or changed remote file isn't marked Complete.

### Lifecycle

- [ ] Pause stops writing and keeps a resumable partial file.
- [ ] Resume checks the offset and the server's `Content-Range`.
- [ ] Remove, restart and closing the app don't leave workers writing.
- [ ] After a restart, unfinished downloads aren't shown as Complete.

### Files

- [ ] Existing files, missing folders, permission errors and a full disk give clear errors.
- [ ] A failed download never leaves a partial file that looks complete.

### Torrents

- [ ] Magnet, http(s) `.torrent` and local `.torrent` sources all start.
- [ ] Pause sticks, resume works, and remove with files deletes the data.

### Extension

- [ ] Capture is off by default; a failed handoff leaves the browser's download running.
- [ ] Only http, https and magnet links are forwarded.

### Android

- [ ] Range validation, segment checks and pause/resume, tested on a physical device.

### Release

- [ ] Clean Windows and Android builds; website lint and build.
- [ ] Artifacts on a versioned GitHub release with SHA-256 checksums and notes.
- [ ] Unsigned zip / `.app` / tar.gz from `core/packaging/` (signed/notarized builds
      still need certificates).
- [ ] Skipped checks and known limits are listed in the release notes.

Local `cargo test --release` of the full Iced GUI can run out of memory on rustc
1.98 with `gpu-allocator` 0.25. GitHub-hosted runners still run that command.
Work around a local OOM with `cargo test` (debug) or
`CARGO_PROFILE_RELEASE_LTO=false cargo test --release --lib --test suite`.
