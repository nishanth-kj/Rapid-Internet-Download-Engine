# Workflow

## Versions

The version is the **name** of the root file `.version_<major>.<minor>.<patch>`, for
example `.version_0.1.2`; its contents are ignored. To change the version, rename it:
`git mv .version_0.1.2 .version_0.1.3`. There must be exactly one such file; builds fail
if there are none or several.
The major number is also the sprint number: `0.1.0` is sprint 0. The desktop build reads
it in `core/build.rs` (as `APP_VERSION`); the packaging scripts, Android's Gradle build and
`release.yml` read it too. `core/Cargo.toml` and `core/vcpkg.json` have no version of their
own (Cargo then uses 0.0.0 internally), so a release only renames that file.

## Branches

- Active work happens on `sprint_<version>`, for example `sprint_0.1.0`.
- Branch features and fixes off the sprint branch, and open PRs against it, not `main`.
- At release, the sprint branch is merged into `main` and tagged `v<version>`.

## CI (`.github/workflows/`)

| Workflow | What it does |
| --- | --- |
| `build-core.yml` | Checks all six extensions (syntax and drift); builds and tests the desktop app on Windows, Linux and macOS |
| `build-android.yml` | Cross-compiles curl and builds the APK |
| `site-ci.yml`, `deploy-site.yml` | Website lint and build, then deploy to GitHub Pages |
| `release.yml` | On a `v<version>` tag: builds every package and publishes the GitHub release |

Path filters keep, for example, a website-only PR from building the apps. Every workflow
runs for pushes and PRs on `main` and `sprint_*` branches.

`build-core.yml` has four jobs: a quick extension check, and Windows, Linux and macOS
builds. Each build installs libtorrent (vcpkg on Windows, apt on Linux, Homebrew on
macOS), runs `cargo build --release` and `cargo test`, and uploads the binary.

## Releases

1. Go through the [release checklist](testing.md#release-checklist).
2. Write the notes in `docs/releases/v<version>.md` (what's new and known limits).
3. Merge the sprint branch into `main`, then tag that commit `v<version>` (matching
   the `.version_<version>` file name) and push the tag.
4. `release.yml` checks the tag against the `.version_<version>` file name, builds everything through
   `build-core.yml` and `build-android.yml`, and publishes the GitHub release with
   `SHA256SUMS.txt`. Versions below 1.0 are marked as pre-releases.
5. `release.yml` then adds the version and its files to `site/src/data/releases.json` on
   the `site-data` branch and redeploys the website, so the download page lists it with
   direct links (the page makes no GitHub API calls). `main` only takes changes through
   pull requests, so the bot doesn't write there; `deploy-site.yml` reads the list from
   `site-data`.

| Platform | Packages (all unsigned) |
| --- | --- |
| Windows x64 | Inno Setup installer `.exe`, `.msi` (WiX), portable `.zip` |
| macOS arm64 | `.dmg` with libtorrent bundled, ad-hoc signed, not notarized |
| Linux x64 | `.AppImage` (libraries bundled), `.deb`, `.tar.gz` |
| Android arm64 | `.apk`, signed with the release key from the `ANDROID_KEYSTORE_*` secrets, or a debug key without them |
| Browser | one `.zip` per extension copy (not Safari) |

Android release signing needs four repository secrets: `ANDROID_KEYSTORE_BASE64`
(the keystore file, base64), `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS` and
`ANDROID_KEY_PASSWORD`. Keep the keystore safe: every later version must be signed
with the same key or phones can't update.

