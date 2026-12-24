use crate::constants::{HelperTool, VideoChoice, VideoFormat};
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
    /// Best resolution in lines, 0 when the site didn't say (playlists don't).
    pub best_height: u32,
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

/// Markers at the start of the lines RIDE asks yt-dlp to print.
const PROGRESS_TAG: &str = "IDR-PROGRESS";
const INFO_TAG: &str = "IDR-INFO";
const FILE_TAG: &str = "IDR-FILE";

/// What one line of yt-dlp's output means.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum VideoLine {
    /// Printed before the download starts.
    Info {
        /// Bytes of all parts together, when the site says.
        size: Option<u64>,
        /// More than one: the link is a playlist.
        videos: u64,
        file: PathBuf,
    },
    Progress(VideoProgress),
    /// The finished file.
    Saved(PathBuf),
}

/// Everything a yt-dlp download needs besides the address.
pub(crate) struct VideoRequest<'a> {
    pub settings: &'a crate::config::Settings,
    pub choice: VideoChoice,
    /// The address is YouTube's.
    pub youtube: bool,
    pub details: crate::services::RequestDetails,
    /// Bytes per second, 0 = no limit.
    pub limit: u64,
    /// Where to save it, without the extension; `None` takes the video's title.
    pub stem: Option<&'a str>,
    pub folder: &'a std::path::Path,
    /// The download's number.
    pub id: i64,
}

/// yt-dlp format options for the chosen container and height limit. The best resolution always
/// wins. At equal resolution MP4 takes H.264 and AAC, which every player opens: yt-dlp's own
/// choice (VP9 or AV1 with Opus) has no picture or no sound in many of them. YouTube names its
/// sizes ("quality"), and copies of one size differ by a few lines, so there the name decides.
fn format_args(format: VideoFormat, max_height: u32, youtube: bool) -> Vec<String> {
    let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
    if format.is_audio() {
        let codec = match format { VideoFormat::AudioM4a => "aac", VideoFormat::AudioOpus => "opus", _ => "" };
        let order = if codec.is_empty() { "lang".to_string() } else { format!("lang,acodec:{codec}") };
        return args(&["-f", "ba/b", "-S", &order, "-x", "--audio-format", format.ext(), "--audio-quality", "0"]);
    }
    let res = if max_height > 0 { format!("res:{max_height}") } else { "res".into() };
    let by_name = |codecs: &str| format!("lang,quality,fps,vcodec:{codecs}").replace(",acodec", ",res,acodec");
    let (order, container) = match format {
        VideoFormat::Webm if youtube => (by_name("vp9,acodec:opus"), "webm/mkv"),
        VideoFormat::Mp4 if youtube => (by_name("h264,acodec:aac"), "mp4"),
        // The second container is used when the first can't hold what the site has.
        VideoFormat::Webm => (format!("lang,{res},fps,vcodec:vp9,acodec:opus"), "webm/mkv"),
        VideoFormat::Mkv => (format!("lang,{res},fps"), "mkv"),
        _ => (format!("lang,{res},fps,vcodec:h264,acodec:aac"), "mp4"),
    };
    let pick = if max_height > 0 {
        let h = max_height;
        // Upright videos are measured by their width, or "720" would pick a tiny one. The last
        // choice is for videos that only exist above the limit.
        format!("bv*[width<={h}][height>{h}]+ba/bv*[height<={h}]+ba/b[height<={h}]/bv*+ba/b")
    } else if youtube {
        "bv+ba/b".into() // its ready-joined files have poor sound
    } else {
        "bv*+ba/b".into()
    };
    args(&["-f", &pick, "-S", &order, "--merge-output-format", container])
}

/// Ends the working name of a sound download. yt-dlp takes the sound out of "Title.webm" and then
/// deletes that file, even when it is a video saved earlier; with this mark it is always its own.
pub(crate) fn audio_mark(id: i64) -> String {
    format!(".ride-{id}")
}

/// All arguments after the shared ones (`VideoSiteServiceImpl::command`), up to the address.
pub(crate) fn download_args(r: &VideoRequest) -> Vec<String> {
    let s = r.settings;
    let mut a = format_args(r.choice.format, r.choice.quality.0, r.youtube);
    let mut add = |list: &[&str]| a.extend(list.iter().map(|x| x.to_string()));
    // --print silences yt-dlp; --progress keeps the progress lines.
    add(&["--newline", "--progress", "--no-playlist", "--playlist-items", "1"]);
    add(&["--progress-template", &format!("download:{PROGRESS_TAG} %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s")]);
    add(&["--print", &format!("before_dl:{INFO_TAG} %(filesize,filesize_approx)s %(playlist_count)s %(filename)s")]);
    add(&["--print", &format!("after_move:{FILE_TAG} %(filepath)s")]);
    let langs = s.video_subtitles.trim().replace(' ', "");
    if !langs.is_empty() && !r.choice.format.is_audio() {
        add(&["--write-subs", "--write-auto-subs", "--sub-langs", &langs, "--embed-subs"]);
    }
    if r.limit > 0 {
        add(&["--limit-rate", &r.limit.to_string()]);
    } else {
        add(&["--concurrent-fragments", "4"]); // streams that come in small pieces
    }
    if let Some(referer) = r.details.referer.as_deref().filter(|v| !v.trim().is_empty()) {
        add(&["--referer", referer]);
    }
    if let Some(cookies) = r.details.cookies.as_deref().filter(|v| !v.trim().is_empty()) {
        add(&["--add-header", &format!("Cookie:{cookies}")]);
    }
    let ffmpeg = crate::services::r#impl::download_service_impl::ffmpeg_program(&s.ffmpeg_path);
    if ffmpeg != "ffmpeg" {
        add(&["--ffmpeg-location", &ffmpeg]);
    }
    let stem = r.stem.map_or("%(title).150B [%(id)s]".to_string(), |stem| stem.replace('%', "%%"));
    let mark = if r.choice.format.is_audio() { audio_mark(r.id) } else { String::new() };
    let name = format!("{stem}{mark}.%(ext)s");
    // The folder can hold a "%" too.
    let folder = r.folder.to_string_lossy().replace('%', "%%");
    add(&["-o", &std::path::Path::new(&folder).join(name).to_string_lossy()]);
    a
}

/// Reads one line of yt-dlp's output (`None`: not one of ours).
pub(crate) fn parse_line(line: &str, format: VideoFormat) -> Option<VideoLine> {
    if let Some(path) = line.strip_prefix(FILE_TAG) {
        return Some(VideoLine::Saved(PathBuf::from(path.trim())));
    }
    if let Some(info) = line.strip_prefix(INFO_TAG) {
        let mut parts = info.trim_start().splitn(3, ' ');
        let mut num = || parts.next().and_then(|v| v.parse::<f64>().ok()).map(|v| v as u64);
        let (size, videos) = (num(), num());
        let mut file = PathBuf::from(parts.next()?.trim());
        if format.is_audio() {
            file.set_extension(format.ext()); // the sound is taken out of the file named here
        }
        return Some(VideoLine::Info { size, videos: videos.unwrap_or(1), file });
    }
    VideoSiteServiceImpl.parse_progress(line).map(VideoLine::Progress)
}

/// What to do after yt-dlp failed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AfterFailure {
    /// Trying again can't help.
    GiveUp,
    /// The connection broke or an address expired: a new run continues the parts.
    TryAgain,
    /// The site probably changed: a newer yt-dlp may read it.
    Update,
}

pub(crate) fn after_failure(error: &str) -> AfterFailure {
    let e = error.to_lowercase();
    let has = |list: &[&str]| list.iter().any(|w| e.contains(w));
    if has(&["private video", "video unavailable", "video is unavailable", "has been removed", "been terminated", "members-only", "not available in your country", "premieres in", "will begin in", "no space left", "confirm your age"]) {
        AfterFailure::GiveUp
    } else if has(&["timed out", "timeout", "connection", "incomplete", "getaddrinfo", "http error 5", "http error 403", "read operation", "eof occurred"]) {
        AfterFailure::TryAgain
    } else {
        AfterFailure::Update
    }
}

/// yt-dlp's message in words that say what to do.
pub(crate) fn explain(error: &str) -> String {
    let e = error.trim().trim_start_matches("ERROR:").trim();
    if e.contains("not a bot") {
        return "The site asks you to prove you're not a robot. Open the video in your browser and send it with the RIDE extension, or try again later.".into();
    }
    if e.contains("confirm your age") || e.contains("Sign in") || e.contains("members-only") {
        return format!("You have to be signed in for this video. Sign in with your browser and send it with the RIDE extension. ({})", e.lines().next().unwrap_or(""));
    }
    if e.is_empty() { "yt-dlp couldn't download this video".into() } else { e.to_string() }
}

/// The helper program being fetched right now (0 = none), for the status shown in the list.
static FETCHING: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// "Getting yt-dlp…" while a video waits for a helper program.
pub fn fetching_helper() -> Option<&'static str> {
    match FETCHING.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some("Getting yt-dlp…"),
        2 => Some("Getting FFmpeg…"),
        _ => None,
    }
}

/// Clears `FETCHING` however the fetch ends (a pause drops it halfway).
struct Fetching;

impl Fetching {
    fn start(what: u8) -> Self {
        FETCHING.store(what, std::sync::atomic::Ordering::Relaxed);
        Self
    }
}

impl Drop for Fetching {
    fn drop(&mut self) {
        FETCHING.store(0, std::sync::atomic::Ordering::Relaxed);
    }
}

/// One helper download at a time, however many videos wait for it.
static ONE_FETCH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// The app's own yt-dlp isn't replaced more often than this.
const UPDATE_AFTER: Duration = Duration::from_secs(24 * 3600);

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
            out.push(VideoEntry { url, title, duration: v["duration"].as_f64().map(|d| d as u64), playlist: s("playlist_title"), best_height: best_height(&v) });
        }
        out
    }
}

pub(crate) fn is_youtube(url: &str) -> bool {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
    ["youtube.com", "youtu.be", "youtube-nocookie.com"].iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

/// The best resolution among a video's formats. The shorter side counts, so an upright
/// 1080x1920 video is 1080 too.
fn best_height(video: &serde_json::Value) -> u32 {
    let side = |f: &serde_json::Value| {
        let get = |k: &str| f[k].as_u64().unwrap_or(0) as u32;
        // Preview pictures ("mhtml") are listed as formats too.
        if f["ext"].as_str() == Some("mhtml") || f["vcodec"].as_str() == Some("none") { 0 } else { get("width").min(get("height")) }
    };
    video["formats"].as_array().into_iter().flatten().map(side).max().unwrap_or(0)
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
    /// Gets what a video download needs and the computer doesn't have yet: yt-dlp, and FFmpeg
    /// to join picture and sound.
    pub(crate) async fn get_ready(ffmpeg_path: &str) -> Result<(), String> {
        Self::ensure_yt_dlp().await?;
        let setting = ffmpeg_path.to_string();
        let have = || {
            let setting = setting.clone();
            async move { tokio::task::spawn_blocking(move || Self::has_ffmpeg(&setting)).await.unwrap_or(false) }
        };
        if !have().await {
            let _one = ONE_FETCH.lock().await;
            if !have().await {
                let _shown = Fetching::start(2);
                if let Err(e) = VideoSiteServiceImpl.fetch_ffmpeg().await {
                    return Err(format!("FFmpeg is needed to join picture and sound, and couldn't be downloaded: {e}"));
                }
            }
        }
        Ok(())
    }

    /// Downloads yt-dlp when there is none.
    async fn ensure_yt_dlp() -> Result<(), String> {
        let have = || async { tokio::task::spawn_blocking(|| Self::yt_dlp().is_some()).await.unwrap_or(false) };
        if have().await {
            return Ok(());
        }
        let _one = ONE_FETCH.lock().await;
        if have().await {
            return Ok(());
        }
        let _shown = Fetching::start(1);
        tracing::info!("yt-dlp is missing; downloading it");
        VideoSiteServiceImpl.fetch_yt_dlp().await.map(|_| ()).map_err(|e| format!("{YT_DLP_MISSING} ({e})"))
    }

    /// Replaces the app's own yt-dlp when it is more than a day old. True when it changed.
    pub(crate) async fn update_yt_dlp() -> bool {
        let old = || {
            let own = tools_dir().join(exe_name("yt-dlp"));
            std::fs::metadata(own).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|age| age > UPDATE_AFTER)
        };
        if !old() {
            return false;
        }
        let _one = ONE_FETCH.lock().await;
        if !old() {
            return true; // another video just did it
        }
        let _shown = Fetching::start(1);
        match VideoSiteServiceImpl.fetch_yt_dlp().await {
            Ok(_) => true,
            Err(e) => {
                tracing::warn!("yt-dlp not updated: {e}");
                false
            }
        }
    }

    /// yt-dlp with the connection options from the settings for `url` (proxy, IPv4 or IPv6).
    pub(crate) async fn command_for(url: &str) -> Result<tokio::process::Command, String> {
        let url = url.to_string();
        tokio::task::spawn_blocking(move || {
            let mut cmd = Self::command()?;
            let settings = crate::services::NetworkServiceImpl::settings_for(&url);
            match settings.ip_version {
                crate::constants::IpVersion::Ipv4 => { cmd.arg("--force-ipv4"); }
                crate::constants::IpVersion::Ipv6 => { cmd.arg("--force-ipv6"); }
                crate::constants::IpVersion::Auto => {}
            }
            match crate::services::NetworkServiceImpl::proxy_address(&settings)? {
                // "System": yt-dlp finds that proxy itself.
                None => {}
                Some(p) if p.is_empty() => { cmd.args(["--proxy", ""]); }
                // Through the environment, so the password isn't in the process list.
                Some(p) => {
                    for name in ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY"] {
                        cmd.env(name, &p);
                    }
                    cmd.env("NO_PROXY", settings.proxy.bypass.replace([' ', ';'], ","));
                }
            }
            Ok(cmd)
        })
        .await
        .map_err(|e| e.to_string())?
    }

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

    /// Downloads an FFmpeg build (gyan.dev on Windows, ffmpeg.martin-riedl.de on macOS, the static
    /// johnvansickle.com build on Linux) and puts ffmpeg (and ffprobe) next to ride.exe, or in
    /// the app's tools folder when the program folder can't be written to.
    pub async fn fetch_ffmpeg(&self) -> Result<PathBuf, String> {
        let mac = |program: &str| {
            let chip = if cfg!(target_arch = "aarch64") { "arm64" } else { "amd64" };
            (format!("https://ffmpeg.martin-riedl.de/redirect/latest/macos/{chip}/release/{program}.zip"), "ffmpeg.zip")
        };
        let archives = if cfg!(windows) {
            vec![("https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip".to_string(), "ffmpeg.zip")]
        } else if cfg!(target_os = "macos") {
            vec![mac("ffmpeg"), mac("ffprobe")]
        } else {
            vec![("https://johnvansickle.com/ffmpeg/releases/ffmpeg-release-amd64-static.tar.xz".to_string(), "ffmpeg.tar.xz")]
        };
        let app_tools = crate::config::Config::app_data_dir().join("tools");
        let work = app_tools.join("ffmpeg-download");
        let _ = std::fs::remove_dir_all(&work);
        std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        for (url, archive) in archives {
            let file = work.join(archive);
            fetch_to(&url, &file).await?;
            if !unpack(file, work.clone()).await {
                return Err("couldn't unpack the FFmpeg download".into());
            }
        }
        // Next to ride.exe when that folder is writable (portable / dev builds), else app data.
        // Never inside a Mac app: a new file there breaks its signature.
        let beside = std::env::current_exe().ok().filter(|_| !cfg!(target_os = "macos")).and_then(|p| p.parent().map(|d| d.to_path_buf()));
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
        Self::ensure_yt_dlp().await?;
        let mut cmd = Self::command_for(url).await?;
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
            return Err(explain(err.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("no videos found")));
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
    fn picks_formats_every_player_opens() {
        let mp4 = format_args(VideoFormat::Mp4, 0, false).join(" ");
        assert_eq!(mp4, "-f bv*+ba/b -S lang,res,fps,vcodec:h264,acodec:aac --merge-output-format mp4");
        let youtube = format_args(VideoFormat::Mp4, 0, true).join(" ");
        assert_eq!(youtube, "-f bv+ba/b -S lang,quality,fps,vcodec:h264,res,acodec:aac --merge-output-format mp4");
        assert!(format_args(VideoFormat::Webm, 0, true).join(" ").contains("lang,quality,fps,vcodec:vp9,res,acodec:opus"));
        let capped = format_args(VideoFormat::Webm, 720, false).join(" ");
        assert!(capped.contains("bv*[width<=720][height>720]+ba/bv*[height<=720]+ba/b[height<=720]/bv*+ba/b"), "{capped}");
        assert!(capped.contains("res:720,fps,vcodec:vp9,acodec:opus") && capped.ends_with("webm/mkv"), "{capped}");
        assert!(format_args(VideoFormat::Mkv, 0, false).join(" ").ends_with("-S lang,res,fps --merge-output-format mkv"));
        for (format, wanted) in [(VideoFormat::AudioM4a, "-S lang,acodec:aac -x --audio-format m4a"), (VideoFormat::AudioMp3, "-S lang -x --audio-format mp3"), (VideoFormat::AudioOpus, "-S lang,acodec:opus -x --audio-format opus")] {
            let a = format_args(format, 720, false).join(" ");
            assert!(a.starts_with("-f ba/b") && a.contains(wanted), "{a}");
        }
    }

    #[test]
    fn passes_names_limits_and_folders_on() {
        let settings = crate::config::Settings { video_subtitles: "en, de".into(), ..Default::default() };
        let make = |stem, limit, format| {
            download_args(&VideoRequest { settings: &settings, choice: VideoChoice { format, ..Default::default() }, youtube: false, details: Default::default(), limit, stem, folder: std::path::Path::new("50% off"), id: 7 })
        };
        let a = make(Some("100% mine"), 1000, VideoFormat::Mp4);
        let out = a.last().unwrap();
        assert!(out.starts_with("50%% off") && out.ends_with("100%% mine.%(ext)s"), "{out}");
        let text = a.join(" ");
        assert!(text.contains("--limit-rate 1000") && !text.contains("--concurrent-fragments"), "{text}");
        assert!(text.contains("--progress ") && text.contains("--sub-langs en,de"), "{text}");
        let text = make(None, 0, VideoFormat::AudioMp3).join(" ");
        assert!(text.contains("--concurrent-fragments 4") && !text.contains("--sub-langs") && text.ends_with("%(title).150B [%(id)s].ride-7.%(ext)s"), "{text}");
    }

    #[test]
    fn reads_every_kind_of_line() {
        let mp4 = VideoFormat::Mp4;
        assert_eq!(parse_line("IDR-INFO 635110 NA C:\\my videos\\a b [id].mp4", mp4), Some(VideoLine::Info { size: Some(635110), videos: 1, file: "C:\\my videos\\a b [id].mp4".into() }));
        assert_eq!(parse_line("IDR-INFO NA 43 a [id].webm", VideoFormat::AudioMp3), Some(VideoLine::Info { size: None, videos: 43, file: "a [id].mp3".into() }));
        assert_eq!(parse_line("IDR-FILE /tmp/a b.mp4", mp4), Some(VideoLine::Saved("/tmp/a b.mp4".into())));
        assert!(matches!(parse_line("IDR-PROGRESS 1 2 NA NA", mp4), Some(VideoLine::Progress(_))));
        assert_eq!(parse_line("[youtube] reading", mp4), None);
        assert_eq!(parse_line("IDR-INFO 1", mp4), None);
    }

    #[test]
    fn knows_which_failures_can_be_solved() {
        assert_eq!(after_failure("ERROR: [youtube] x: Private video. Sign in"), AfterFailure::GiveUp);
        assert_eq!(after_failure("ERROR: unable to download video data: HTTP Error 403: Forbidden"), AfterFailure::TryAgain);
        assert_eq!(after_failure("ERROR: The read operation timed out"), AfterFailure::TryAgain);
        assert_eq!(after_failure("ERROR: [youtube] x: Unable to extract player"), AfterFailure::Update);
        assert!(explain("ERROR: [youtube] x: Sign in to confirm you're not a bot").contains("extension"));
        assert!(explain("ERROR: Sign in to confirm your age").starts_with("You have to be signed in"));
        assert_eq!(explain("ERROR: [youtube] x: Video unavailable"), "[youtube] x: Video unavailable");
        assert_eq!(explain(""), "yt-dlp couldn't download this video");
    }

    #[test]
    fn says_what_is_being_fetched() {
        {
            let _shown = Fetching::start(2);
            assert_eq!(fetching_helper(), Some("Getting FFmpeg…"));
        }
        assert_eq!(fetching_helper(), None);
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
        assert_eq!(e[1].best_height, 0);
        let one = r#"{"id":"a","title":"T","webpage_url":"https://youtu.be/a","formats":[{"ext":"mhtml","width":9000,"height":9000},{"vcodec":"avc1","width":1080,"height":1920},{"vcodec":"none"}]}"#;
        assert_eq!(v.parse_entries(one, "").first().map(|e| e.best_height), Some(1080));
    }
}
