use crate::constants::HelperTool;
use crate::services::{ProcessTree, VideoSiteServiceTrait};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

/// One video found on a page or in a playlist.
#[derive(Debug, Clone, PartialEq)]
pub struct VideoEntry {
    pub url: String,
    pub title: String,
    /// Seconds, when the site says.
    pub duration: Option<u64>,
    /// Playlist (or channel) title, empty for a single video.
    pub playlist: String,
}

/// Progress of a running yt-dlp download.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed: f64,
}

pub struct VideoSiteServiceImpl;

/// Sites whose pages yt-dlp reads (a short list of common ones; the Link Grabber can still
/// try any page).
const VIDEO_HOSTS: &[&str] = &[
    "youtube.com", "youtu.be", "music.youtube.com", "vimeo.com", "dailymotion.com", "twitch.tv", "tiktok.com",
    "instagram.com", "x.com", "twitter.com", "facebook.com", "fb.watch", "reddit.com", "soundcloud.com",
    "bilibili.com", "bandcamp.com", "rumble.com", "odysee.com", "streamable.com", "archive.org",
];

/// Marker at the start of our progress lines.
pub(crate) const PROGRESS_TAG: &str = "IDR-PROGRESS";

impl VideoSiteServiceTrait for VideoSiteServiceImpl {
    fn is_video_page(&self, url: &str) -> bool {
        let Ok(u) = url::Url::parse(url) else { return false };
        let host = u.host_str().unwrap_or("").to_ascii_lowercase();
        let known = VIDEO_HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{}", h)));
        // archive.org: only item pages, not direct files.
        known && !(host.ends_with("archive.org") && !u.path().starts_with("/details/"))
    }

    fn parse_progress(&self, line: &str) -> Option<VideoProgress> {
        // "IDR-PROGRESS <downloaded> <total or NA> <estimate or NA> <speed or NA>"
        let mut parts = line.trim().strip_prefix(PROGRESS_TAG)?.split_whitespace();
        let num = |s: Option<&str>| s.and_then(|v| v.parse::<f64>().ok());
        let downloaded = num(parts.next())? as u64;
        let total = num(parts.next());
        let estimate = num(parts.next());
        let speed = num(parts.next()).unwrap_or(0.0);
        Some(VideoProgress { downloaded, total: total.or(estimate).map(|t| t as u64), speed })
    }

    fn parse_entries(&self, output: &str, page_url: &str) -> Vec<VideoEntry> {
        let mut out = Vec::new();
        for line in output.lines().filter(|l| l.trim_start().starts_with('{')) {
            let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { continue };
            let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
            // Flat playlist entries give "url"; a single video gives "webpage_url".
            let url = [s("webpage_url"), s("url"), s("original_url")]
                .into_iter()
                .find(|u| u.starts_with("http"))
                .or_else(|| {
                    let id = s("id");
                    (!id.is_empty() && s("ie_key").eq_ignore_ascii_case("youtube")).then(|| format!("https://www.youtube.com/watch?v={}", id))
                })
                .unwrap_or_else(|| page_url.to_string());
            let title = match s("title") {
                t if t.is_empty() => s("id"),
                t => t,
            };
            out.push(VideoEntry { url, title, duration: v["duration"].as_f64().map(|d| d as u64), playlist: s("playlist_title") });
        }
        out
    }
}

/// Shown when a video can't be read because yt-dlp is missing. The UI offers to get it.
pub const YT_DLP_MISSING: &str = "yt-dlp isn't installed. Use Get yt-dlp to add it.";

/// Name a video has until its title is known.
pub const VIDEO_PLACEHOLDER: &str = "video.mp4";

/// True for `video` and the numbered copies `video (2)`: names the app made up, which the
/// video's title replaces.
pub(crate) fn is_placeholder_stem(stem: &str) -> bool {
    let rest = stem.strip_prefix("video").unwrap_or("?").trim();
    rest.is_empty() || rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')).is_some_and(|n| n.parse::<u32>().is_ok())
}

/// Versions up to 0.1.1 saved the error text as the name of a video they couldn't read.
pub(crate) fn is_error_as_name(url: &str, filename: &str) -> bool {
    VideoSiteServiceImpl.is_video_page(url)
        && ["yt-dlp isn't installed", "yt-dlp took too long", "no videos found", "ERROR: "].iter().any(|p| filename.starts_with(p))
}

/// Node.js 22 is the oldest version yt-dlp accepts. `version` is what `node --version` prints.
fn node_is_new_enough(version: &str) -> bool {
    version.trim().trim_start_matches('v').split('.').next().and_then(|m| m.parse::<u32>().ok()).is_some_and(|m| m >= 22)
}

fn exe_name(name: &str) -> String {
    if cfg!(windows) { format!("{}.exe", name) } else { name.to_string() }
}

pub(crate) fn tools_dir() -> PathBuf {
    crate::config::Config::app_data_dir().join("tools")
}

/// The first folder on PATH that holds `name`.
fn on_path(name: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(exe_name(name))).find(|p| p.is_file())
}

/// Saves `url` as `path`. The old file stays until the new one is complete.
pub(crate) async fn fetch_to(url: &str, path: &std::path::Path) -> Result<(), String> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(900)).build().map_err(|e| e.to_string())?;
    let resp = client.get(url).send().await.map_err(|e| e.without_url().to_string())?;
    if !resp.status().is_success() {
        return Err(format!("the download site answered {}", resp.status()));
    }
    let expected = resp.content_length();
    let bytes = resp.bytes().await.map_err(|e| e.without_url().to_string())?;
    if bytes.is_empty() || expected.is_some_and(|n| n != bytes.len() as u64) {
        return Err("the download was incomplete".into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let part = path.with_extension("part");
    std::fs::write(&part, &bytes).and_then(|_| std::fs::rename(&part, path)).map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

/// Lets the user run a downloaded program (macOS, Linux).
pub(crate) fn make_executable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755));
    }
    let _ = path;
}

/// Unpacks a .zip or .tar.xz with the system's own tools.
pub(crate) async fn unpack(archive: PathBuf, into: PathBuf) -> bool {
    tokio::task::spawn_blocking(move || {
        let mut cmd = if cfg!(windows) {
            let mut c = std::process::Command::new("powershell");
            // Paths go through the environment, so quotes and spaces in them are safe.
            c.args(["-NoProfile", "-Command", "Expand-Archive -Force -LiteralPath $env:RIDE_ZIP -DestinationPath $env:RIDE_INTO"])
                .env("RIDE_ZIP", &archive)
                .env("RIDE_INTO", &into);
            c
        } else if archive.extension().is_some_and(|e| e == "zip") {
            let mut c = std::process::Command::new("unzip");
            c.arg("-o").arg(&archive).arg("-d").arg(&into);
            c
        } else {
            let mut c = std::process::Command::new("tar");
            c.arg("-xJf").arg(&archive).arg("-C").arg(&into);
            c
        };
        quiet(&mut cmd);
        cmd.status().map(|s| s.success()).unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

/// Is this helper program on the computer? Runs programs to find out, so call it off the UI thread.
pub fn has_tool(tool: HelperTool, settings: &crate::config::Settings) -> bool {
    match tool {
        HelperTool::YtDlp => VideoSiteServiceImpl::yt_dlp().is_some(),
        HelperTool::Ffmpeg => VideoSiteServiceImpl::has_ffmpeg(&settings.ffmpeg_path),
        HelperTool::SevenZip => crate::services::ExtractServiceImpl::seven_zip(&settings.extraction).is_some(),
        HelperTool::Deno => VideoSiteServiceImpl::has_deno(),
    }
}

/// Downloads a helper program from its makers and returns where it was saved.
pub async fn fetch_tool(tool: HelperTool) -> Result<PathBuf, String> {
    match tool {
        HelperTool::YtDlp => VideoSiteServiceImpl.fetch_yt_dlp().await,
        HelperTool::Ffmpeg => VideoSiteServiceImpl.fetch_ffmpeg().await,
        HelperTool::SevenZip => crate::services::ExtractServiceImpl.fetch_seven_zip().await,
        HelperTool::Deno => VideoSiteServiceImpl.fetch_deno().await,
    }
}

impl VideoSiteServiceImpl {
    /// yt-dlp, ready for more arguments. YouTube hides some qualities unless yt-dlp can run
    /// JavaScript: Deno is found through PATH, Node.js has to be named.
    pub fn command() -> Result<tokio::process::Command, String> {
        let exe = Self::yt_dlp().ok_or(YT_DLP_MISSING)?;
        let tools = tools_dir();
        let mut cmd = tokio::process::Command::new(&exe);
        cmd.args(["--no-warnings", "--no-colors"]);
        // Text in the output (titles, paths) is read as UTF-8 whatever the system language is.
        cmd.env("PYTHONUTF8", "1").args(["--encoding", "utf-8"]);
        let path = std::env::var_os("PATH").unwrap_or_default();
        if let Ok(joined) = std::env::join_paths(std::iter::once(tools.clone()).chain(std::env::split_paths(&path))) {
            cmd.env("PATH", joined);
        }
        // Only the app's own copy is sure to be new enough to know this option.
        if !Self::has_deno() && exe.starts_with(&tools) {
            if let Some(node) = Self::node() {
                cmd.arg("--js-runtimes").arg(format!("node:{}", node.display()));
            }
        }
        Ok(cmd)
    }

    pub fn has_deno() -> bool {
        tools_dir().join(exe_name("deno")).is_file() || on_path("deno").is_some()
    }

    /// An installed Node.js that yt-dlp accepts.
    fn node() -> Option<PathBuf> {
        let node = on_path("node")?;
        let mut cmd = std::process::Command::new(&node);
        cmd.arg("--version");
        quiet(&mut cmd);
        let out = cmd.output().ok()?;
        node_is_new_enough(&String::from_utf8_lossy(&out.stdout)).then_some(node)
    }

    /// Downloads Deno (runs YouTube's JavaScript for yt-dlp) into the app's tools folder.
    pub async fn fetch_deno(&self) -> Result<PathBuf, String> {
        let asset = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", _) => "deno-x86_64-pc-windows-msvc.zip",
            ("macos", "aarch64") => "deno-aarch64-apple-darwin.zip",
            ("macos", _) => "deno-x86_64-apple-darwin.zip",
            (_, "aarch64") => "deno-aarch64-unknown-linux-gnu.zip",
            _ => "deno-x86_64-unknown-linux-gnu.zip",
        };
        let zip = tools_dir().join("deno.zip");
        fetch_to(&format!("https://github.com/denoland/deno/releases/latest/download/{}", asset), &zip).await?;
        let ok = unpack(zip.clone(), tools_dir()).await;
        let _ = std::fs::remove_file(&zip);
        let deno = tools_dir().join(exe_name("deno"));
        make_executable(&deno);
        if ok && deno.is_file() { Ok(deno) } else { Err("couldn't unpack Deno".into()) }
    }

    /// The app's own copy (Options › Link grabber › Get yt-dlp), then the usual install places.
    pub fn yt_dlp() -> Option<PathBuf> {
        let exe = if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" };
        let own = crate::config::Config::app_data_dir().join("tools").join(exe);
        if own.is_file() {
            return Some(own);
        }
        let mut places: Vec<PathBuf> = Vec::new();
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            places.push(PathBuf::from(local).join("Microsoft").join("WinGet").join("Links").join(exe));
        }
        places.extend(["/usr/local/bin/yt-dlp", "/usr/bin/yt-dlp", "/opt/homebrew/bin/yt-dlp"].iter().map(PathBuf::from));
        if let Some(p) = places.into_iter().find(|p| p.is_file()) {
            return Some(p);
        }
        let mut probe = std::process::Command::new(exe);
        probe.arg("--version").stdout(Stdio::null()).stderr(Stdio::null());
        quiet(&mut probe);
        probe.status().ok().filter(|s| s.success()).map(|_| PathBuf::from(exe))
    }

    /// True when FFmpeg runs (the one in the settings, next to the app, in its tools folder or
    /// on the PATH).
    pub fn has_ffmpeg(setting: &str) -> bool {
        let mut probe = std::process::Command::new(crate::services::r#impl::download_service_impl::ffmpeg_program(setting));
        probe.arg("-version").stdout(Stdio::null()).stderr(Stdio::null());
        quiet(&mut probe);
        probe.status().is_ok_and(|s| s.success())
    }

    /// Downloads the official yt-dlp program from its GitHub releases into the app's tools
    /// folder. Returns where it was saved.
    pub async fn fetch_yt_dlp(&self) -> Result<PathBuf, String> {
        let (asset, name) = if cfg!(windows) {
            ("yt-dlp.exe", "yt-dlp.exe")
        } else if cfg!(target_os = "macos") {
            ("yt-dlp_macos", "yt-dlp")
        } else {
            ("yt-dlp", "yt-dlp")
        };
        let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{}", asset);
        let path = tools_dir().join(name);
        fetch_to(&url, &path).await?;
        make_executable(&path);
        // Optional: without it YouTube still works, with fewer qualities to choose from.
        if !Self::has_deno() && Self::node().is_none() {
            if let Err(e) = self.fetch_deno().await {
                tracing::warn!("Deno not installed ({}); YouTube may offer fewer qualities", e);
            }
        }
        Ok(path)
    }

    /// Downloads an FFmpeg build (gyan.dev on Windows, evermeet.cx on macOS, the static
    /// johnvansickle.com build on Linux) and puts ffmpeg (and ffprobe) next to ride.exe, or in
    /// the app's tools folder when the program folder can't be written to.
    pub async fn fetch_ffmpeg(&self) -> Result<PathBuf, String> {
        let (url, archive) = if cfg!(windows) {
            ("https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip", "ffmpeg.zip")
        } else if cfg!(target_os = "macos") {
            ("https://evermeet.cx/ffmpeg/getrelease/zip", "ffmpeg.zip")
        } else {
            ("https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz", "ffmpeg.tar.xz")
        };
        let app_tools = crate::config::Config::app_data_dir().join("tools");
        let work = app_tools.join("ffmpeg-download");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let file = work.join(archive);
        fetch_to(url, &file).await?;
        if !unpack(file, work.clone()).await {
            return Err("couldn't unpack the FFmpeg download".into());
        }
        // Next to ride.exe when that folder is writable (portable / dev builds), else app data.
        let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let writable = beside.as_ref().is_some_and(|d| {
            let probe = d.join(".idr-write-test");
            let ok = std::fs::write(&probe, b"").is_ok();
            let _ = std::fs::remove_file(&probe);
            ok
        });
        let tools = if writable { beside.unwrap() } else { app_tools.clone() };
        let mut found = None;
        for name in ["ffmpeg", "ffprobe"] {
            if let Some(src) = find_file(&work, &exe_name(name), 5) {
                let dst = tools.join(exe_name(name));
                std::fs::copy(&src, &dst).map_err(|e| e.to_string())?;
                make_executable(&dst);
                if name == "ffmpeg" {
                    found = Some(dst);
                }
            }
        }
        let _ = std::fs::remove_dir_all(&work);
        found.ok_or_else(|| "the download didn't contain ffmpeg".to_string())
    }

    /// The videos behind a link: one entry for a single video, all of them for a playlist
    /// or channel (without downloading anything).
    pub async fn expand(&self, url: &str) -> Result<Vec<VideoEntry>, String> {
        let mut cmd = Self::command()?;
        cmd.args(["--flat-playlist", "--dump-json", "--ignore-errors", "--"]).arg(url).stdout(Stdio::piped()).stderr(Stdio::piped());
        // Dropped on a timeout too, which ends yt-dlp.
        let (child, tree) = ProcessTree::spawn(&mut cmd).map_err(|e| e.to_string())?;
        let out = tokio::time::timeout(Duration::from_secs(90), child.wait_with_output())
            .await
            .map_err(|_| "yt-dlp took too long to read the page".to_string())?
            .map_err(|e| e.to_string())?;
        tree.finished();
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        let entries = self.parse_entries(&text, url);
        if entries.is_empty() {
            let err = String::from_utf8_lossy(&out.stderr);
            let msg = err.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("no videos found").trim().trim_start_matches("ERROR:").trim().to_string();
            return Err(msg);
        }
        Ok(entries)
    }
}

/// First file called `name` under `dir` (up to `depth` folders down).
fn find_file(dir: &std::path::Path, name: &str, depth: u32) -> Option<PathBuf> {
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let p = e.path();
        if p.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return Some(p);
        }
        if p.is_dir() && depth > 0 {
            if let Some(f) = find_file(&p, name, depth - 1) {
                return Some(f);
            }
        }
    }
    None
}

/// No console window for the helper on Windows.
fn quiet(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let _ = cmd;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_video_pages() {
        let v = VideoSiteServiceImpl;
        assert!(v.is_video_page("https://www.youtube.com/watch?v=aqz-KE-bpKQ"));
        assert!(v.is_video_page("https://youtu.be/aqz-KE-bpKQ"));
        assert!(v.is_video_page("https://www.youtube.com/playlist?list=PL123"));
        assert!(v.is_video_page("https://vimeo.com/1084537"));
        assert!(v.is_video_page("https://archive.org/details/BigBuckBunny_124"));
        assert!(!v.is_video_page("https://archive.org/download/x/x.mp4"));
        assert!(!v.is_video_page("https://example.com/video.mp4"));
        assert!(!v.is_video_page("https://notyoutube.com/x"));
    }

    #[test]
    fn knows_made_up_names() {
        assert!(is_placeholder_stem("video") && is_placeholder_stem("video (2)"));
        assert!(!is_placeholder_stem("video one") && !is_placeholder_stem("My video") && !is_placeholder_stem("video (x)"));
        let yt = "https://youtu.be/aqz-KE-bpKQ";
        assert!(is_error_as_name(yt, "yt-dlp isn't installed (Options › Link grabber › Get yt-dlp)"));
        assert!(is_error_as_name(yt, "ERROR: [youtube] aqz: Video unavailable"));
        assert!(!is_error_as_name(yt, "Big Buck Bunny.mp4"));
        assert!(!is_error_as_name("https://example.com/a", "ERROR: x"));
    }

    #[test]
    fn checks_the_node_version() {
        assert!(node_is_new_enough("v24.18.1\n") && node_is_new_enough("22.0.0"));
        assert!(!node_is_new_enough("v20.18.1") && !node_is_new_enough("") && !node_is_new_enough("vX"));
    }

    #[test]
    fn reads_progress_and_entries() {
        let v = VideoSiteServiceImpl;
        assert_eq!(
            v.parse_progress("IDR-PROGRESS 1048576 4194304 NA 524288.5"),
            Some(VideoProgress { downloaded: 1048576, total: Some(4194304), speed: 524288.5 })
        );
        assert_eq!(v.parse_progress("IDR-PROGRESS 10 NA 2000 NA").map(|p| p.total), Some(Some(2000)));
        assert_eq!(v.parse_progress("[download] 50%"), None);

        let flat = r#"{"_type":"url","ie_key":"Youtube","id":"aaa","url":"https://www.youtube.com/watch?v=aaa","title":"One","duration":61.0,"playlist_title":"My list"}
{"_type":"url","ie_key":"Youtube","id":"bbb","title":"Two","playlist_title":"My list"}
WARNING: something"#;
        let e = v.parse_entries(flat, "https://www.youtube.com/playlist?list=X");
        assert_eq!(e.len(), 2);
        assert_eq!((e[0].title.as_str(), e[0].duration, e[0].playlist.as_str()), ("One", Some(61), "My list"));
        assert_eq!(e[1].url, "https://www.youtube.com/watch?v=bbb");
    }
}
