use crate::config::Settings;
use crate::config::{
    MAX_CONNECTIONS, MIN_CONNECTIONS, PROGRESS_POLL_INTERVAL, WORKER_RETRY_DELAY,
};
use crate::exception::{DownloadException, IdmException, NetworkException, Result, StorageException};
use crate::model::{DownloadId, DownloadStatus};
use crate::services::{DownloadSegment, DownloadSnapshot};
use crate::services::DownloadServiceTrait;
use crate::services::NetworkServiceImpl;
use futures::StreamExt;
use parking_lot::RwLock;
use std::future::Future;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::fs::OpenOptions;
use tokio::io::{AsyncSeekExt, AsyncWriteExt};
use tokio::sync::broadcast;
use tracing::{error, info, warn};
use crate::services::*;

pub struct DownloadServiceImpl {
    pub id: DownloadId,
    pub url: String,
    /// Where the finished file goes; changes if "move finished files" relocates it.
    destination: RwLock<PathBuf>,
    filename: RwLock<String>,
    pub total_bytes: Arc<AtomicU64>,
    pub downloaded_bytes: Arc<AtomicU64>,
    pub status: Arc<RwLock<DownloadStatus>>,
    pub stop_requested: Arc<AtomicBool>,
    pub error_message: Arc<RwLock<Option<String>>>,
    pub client: NetworkServiceImpl,
    pub settings: Settings,
    /// Last measured transfer rate (f64 bits) so polled snapshots keep the live speed.
    live_speed_bits: Arc<AtomicU64>,
    /// Last known segment layout so polled snapshots keep the connection map.
    live_segments: Arc<RwLock<Vec<DownloadSegment>>>,
    snapshot_tx: broadcast::Sender<DownloadSnapshot>,
    /// Other addresses serving the same file.
    mirrors: RwLock<Vec<String>>,
    /// The address that answered the probe (`url` or a mirror).
    active_url: RwLock<String>,
    /// This download's own speed limit (bytes/s, 0 = none), on top of the global one.
    pub task_limit: Arc<TaskLimiter>,
    /// Format and quality picked for this video; None = the ones in Options.
    video: RwLock<Option<crate::constants::VideoChoice>>,
}

/// How one run of yt-dlp ended.
enum VideoRun {
    /// Paused or removed.
    Stopped,
    Saved(PathBuf),
    /// Another file or download already has this name; nothing was downloaded.
    NameTaken(PathBuf),
    /// yt-dlp's error line.
    Failed(String),
}

/// Names of videos on their way, so two downloads of one video don't write the same parts.
static VIDEO_NAMES: parking_lot::Mutex<std::collections::BTreeMap<PathBuf, DownloadId>> = parking_lot::Mutex::new(std::collections::BTreeMap::new());

/// A per-download speed limit: callers wait so that no more than `limit` bytes pass per second.
#[derive(Default)]
pub struct TaskLimiter {
    limit: AtomicU64,
    window: parking_lot::Mutex<(Option<std::time::Instant>, u64)>,
}

impl TaskLimiter {
    pub fn set(&self, bytes_per_sec: u64) {
        self.limit.store(bytes_per_sec, Ordering::Relaxed);
    }

    pub fn get(&self) -> u64 {
        self.limit.load(Ordering::Relaxed)
    }

    pub async fn take(&self, n: usize) {
        let limit = self.get();
        if limit == 0 {
            return;
        }
        let wait = {
            let mut w = self.window.lock();
            let now = std::time::Instant::now();
            let start = *w.0.get_or_insert(now);
            if now.duration_since(start).as_secs_f64() > 1.0 {
                *w = (Some(now), 0);
            }
            w.1 += n as u64;
            let due = w.1 as f64 / limit as f64;
            let spent = now.duration_since(w.0.unwrap_or(now)).as_secs_f64();
            due - spent
        };
        if wait > 0.0 {
            tokio::time::sleep(std::time::Duration::from_secs_f64(wait.min(5.0))).await;
        }
    }
}

impl DownloadServiceImpl {
    pub fn new(
        id: DownloadId,
        url: String,
        destination: PathBuf,
        settings: Settings,
    ) -> Result<Self> {
        let filename = destination
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("download.bin")
            .to_string();

        let (snapshot_tx, _) = broadcast::channel(32);
        let client = NetworkServiceImpl::for_url(&url)?;

        Ok(Self {
            id,
            url,
            destination: RwLock::new(destination),
            filename: RwLock::new(filename),
            total_bytes: Arc::new(AtomicU64::new(0)),
            downloaded_bytes: Arc::new(AtomicU64::new(0)),
            status: Arc::new(RwLock::new(DownloadStatus::Queued)),
            stop_requested: Arc::new(AtomicBool::new(false)),
            error_message: Arc::new(RwLock::new(None)),
            client,
            settings,
            live_speed_bits: Arc::new(AtomicU64::new(0)),
            live_segments: Arc::new(RwLock::new(Vec::new())),
            snapshot_tx,
            mirrors: RwLock::new(Vec::new()),
            active_url: RwLock::new(String::new()),
            task_limit: Arc::new(TaskLimiter::default()),
            video: RwLock::new(None),
        })
    }

    /// Referer / cookies from the browser, sent with every request for this download.
    pub fn set_request_details(&self, details: crate::services::RequestDetails) {
        self.client.set_request_details(details);
    }

    /// Saves this address as a video in the given format and quality.
    pub fn set_video_choice(&self, choice: crate::constants::VideoChoice) {
        *self.video.write() = Some(choice);
    }

    fn video_choice(&self) -> crate::constants::VideoChoice {
        self.video.read().unwrap_or(crate::constants::VideoChoice {
            format: self.settings.video_format,
            quality: crate::constants::VideoQuality(self.settings.video_max_height),
        })
    }

    /// yt-dlp downloads it: a page on a known video site, or one the Link Grabber found a video on.
    fn is_video(&self) -> bool {
        self.video.read().is_some() || crate::services::VideoSiteServiceTrait::is_video_page(&crate::services::VideoSiteServiceImpl, &self.url)
    }

    pub fn request_details(&self) -> crate::services::RequestDetails {
        self.client.request_details()
    }

    /// Other addresses for the same file; used when the main one fails and to spread
    /// connections when they report the same size.
    pub fn set_mirrors(&self, mirrors: Vec<String>) {
        *self.mirrors.write() = mirrors;
    }

    pub fn mirrors(&self) -> Vec<String> {
        self.mirrors.read().clone()
    }

    fn active_url(&self) -> String {
        let a = self.active_url.read().clone();
        if a.is_empty() { self.url.clone() } else { a }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadSnapshot> {
        self.snapshot_tx.subscribe()
    }

    pub fn destination(&self) -> PathBuf {
        self.destination.read().clone()
    }

    fn temp_path(&self) -> PathBuf {
        crate::utils::prepare_temp_sidecar(&self.destination())
    }

    pub fn filename(&self) -> String {
        self.filename.read().clone()
    }

    /// Marks a finished download as failed (e.g. checksum mismatch) and tells listeners.
    pub fn mark_error(&self, message: String) {
        *self.error_message.write() = Some(message);
        *self.status.write() = DownloadStatus::Error;
        let _ = self.snapshot_tx.send(self.get_snapshot());
    }

    /// Points the task at the file's new location and tells listeners.
    pub fn set_destination(&self, path: PathBuf) {
        if let Some(name) = path.file_name() {
            *self.filename.write() = name.to_string_lossy().into_owned();
        }
        *self.destination.write() = path;
        let _ = self.snapshot_tx.send(self.get_snapshot());
    }

    pub fn get_snapshot(&self) -> DownloadSnapshot {
        let total = self.total_bytes.load(Ordering::Relaxed);
        let downloaded = self.downloaded_bytes.load(Ordering::Relaxed);
        let status = *self.status.read();
        let error_message = self.error_message.read().clone();
        let speed = if status == DownloadStatus::Downloading {
            f64::from_bits(self.live_speed_bits.load(Ordering::Relaxed))
        } else {
            0.0
        };
        let segments = self.live_segments.read().clone();
        let segment_count = segments.len().max(1);

        let mut snapshot = DownloadSnapshot {
            id: self.id,
            url: self.url.clone(),
            destination: self.destination().to_string_lossy().to_string(),
            filename: self.filename(),
            total_bytes: total,
            downloaded_bytes: downloaded,
            speed_bytes_per_sec: speed,
            status,
            segment_count,
            segments,
            is_torrent: false,
            peers: 0,
            seeds: 0,
            error_message,
            progress_percent: 0.0,
            eta_seconds: None,
        };
        snapshot.progress_percent = snapshot.calculate_progress();
        snapshot.eta_seconds = snapshot.calculate_eta();
        snapshot
    }

    /// Puts a task back into the state saved in the database (used at startup).
    pub fn restore_state(&self, status: DownloadStatus, downloaded: u64, total: u64) {
        self.total_bytes.store(total, Ordering::SeqCst);
        self.downloaded_bytes.store(downloaded, Ordering::SeqCst);
        // Unfinished downloads come back paused; the user (or the queue) resumes them.
        *self.status.write() = match status {
            DownloadStatus::Completed | DownloadStatus::Error => status,
            _ => DownloadStatus::Paused,
        };
    }

    /// Restores the last saved segment map so a segmented resume can continue in place.
    pub fn restore_segments(&self, segments: Vec<DownloadSegment>) {
        *self.live_segments.write() = segments;
    }

    /// Waiting for a free download slot.
    pub fn mark_queued(&self) {
        self.stop_requested.store(false, Ordering::SeqCst);
        *self.status.write() = DownloadStatus::Queued;
        let _ = self.snapshot_tx.send(self.get_snapshot());
    }

    pub fn status(&self) -> DownloadStatus {
        *self.status.read()
    }

    pub fn pause(&self) {
        self.stop_requested.store(true, Ordering::SeqCst);
        *self.status.write() = DownloadStatus::Paused;
        let _ = self.snapshot_tx.send(self.get_snapshot());
    }

    pub fn resume(&self) {
        self.stop_requested.store(false, Ordering::SeqCst);
        *self.status.write() = DownloadStatus::Downloading;
        let _ = self.snapshot_tx.send(self.get_snapshot());
    }

    /// Tells a running download to stop without changing what the list shows.
    pub fn request_stop(&self) {
        self.stop_requested.store(true, Ordering::SeqCst);
    }

    /// Deletes the partly downloaded data. Call it once the download has stopped.
    pub fn remove_partial_files(&self) {
        if self.status() == DownloadStatus::Completed {
            return;
        }
        let _ = std::fs::remove_file(self.temp_path());
        if !self.is_video() {
            return;
        }
        self.release_names();
        // yt-dlp's own parts: "<name>.f137.mp4", "….part", "….temp.mp4", "….ytdl".
        let dest = self.destination();
        let (Some(dir), Some(stem)) = (dest.parent(), dest.file_stem().map(|s| s.to_string_lossy().into_owned())) else { return };
        if crate::services::r#impl::video_site_service_impl::is_placeholder_stem(&stem) {
            return; // the title isn't known, so the parts can't be told apart from other files
        }
        // A sound download's files all carry its mark; the others can belong to the video itself.
        if self.video_choice().format.is_audio() {
            self.remove_marked_files(dir, &stem);
            return;
        }
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if is_yt_dlp_part(&stem, &e.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Deletes the working files of this sound download.
    fn remove_marked_files(&self, dir: &Path, stem: &str) {
        let marked = format!("{stem}{}.", crate::services::r#impl::video_site_service_impl::audio_mark(self.id));
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&marked) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// An error when `needed` more bytes (plus the reserve from Options) don't fit on the drive.
    fn check_space(&self, needed: u64) -> Result<()> {
        let needed = needed.saturating_add(self.settings.min_free_space_mb * 1024 * 1024);
        let free = crate::services::PlatformServiceTrait::free_space(&crate::services::PlatformServiceImpl, &self.destination());
        match free.filter(|f| *f < needed) {
            Some(free) => Err(IdmException::Storage(StorageException::InsufficientSpace {
                path: self.destination().display().to_string(),
                required_bytes: needed,
                available_bytes: free,
            })),
            None => Ok(()),
        }
    }

    pub async fn run(&self) -> Result<()> {
        self.stop_requested.store(false, Ordering::SeqCst);
        *self.status.write() = DownloadStatus::Downloading;
        *self.error_message.write() = None;

        info!("Starting download #{} for {}", self.id, self.url);

        if let Some(parent) = self.destination().parent() {
            tokio::fs::create_dir_all(parent)
                .await
                .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        }

        // Pages on video sites (YouTube, Vimeo, …): yt-dlp reads the page and downloads.
        if self.is_video() {
            let res = self.run_video_site().await;
            self.finish(res).await;
            return Ok(());
        }

        // Video streams (HLS playlists) take their own path: no probe, no ranges.
        if crate::services::HlsServiceImpl.is_hls_url(&self.url) {
            let res = self.run_hls().await;
            self.finish(res).await;
            return Ok(());
        }
        if crate::services::DashServiceTrait::is_dash_url(&crate::services::DashServiceImpl, &self.url) {
            let res = self.run_dash().await;
            self.finish(res).await;
            return Ok(());
        }

        *self.active_url.write() = self.url.clone();
        let mut probed = self.client.probe(&self.url).await;
        if let Err(e) = &probed {
            // The main address failed: try the mirrors in order.
            for m in self.mirrors() {
                if let Ok(c) = self.client.probe(&m).await {
                    warn!("Download #{}: main address failed ({}), using mirror {}", self.id, e, m);
                    *self.active_url.write() = m;
                    probed = Ok(c);
                    break;
                }
            }
        }
        let caps = match probed {
            Ok(c) => c,
            Err(e) => {
                let err_msg = format!("Probe failed: {}", e);
                *self.error_message.write() = Some(err_msg.clone());
                *self.status.write() = DownloadStatus::Error;
                let _ = self.snapshot_tx.send(self.get_snapshot());
                return Err(e);
            }
        };

        if let Some(len) = caps.content_length {
            self.total_bytes.store(len, Ordering::SeqCst);
            // Keep a reserve of free space (Options › Advanced).
            let already = self.downloaded_bytes.load(Ordering::SeqCst);
            if let Err(e) = self.check_space(len.saturating_sub(already)) {
                *self.error_message.write() = Some(e.to_string());
                *self.status.write() = DownloadStatus::Error;
                let _ = self.snapshot_tx.send(self.get_snapshot());
                return Err(e);
            }
        }
        let server_date = caps.last_modified.clone();

        let res = if caps.is_segmented_download_supported() {
            let total_len = caps.content_length.unwrap();
            match self.run_segmented(total_len).await {
                // The probe said ranges work but real requests got 200: use one connection.
                Err(IdmException::Network(NetworkException::RangeNotSupported(why))) => {
                    warn!("Download #{}: ranges refused ({}), using a single connection", self.id, why);
                    let _ = tokio::fs::remove_file(self.temp_path()).await;
                    self.downloaded_bytes.store(0, Ordering::SeqCst);
                    self.live_segments.write().clear();
                    self.run_single_stream().await
                }
                other => other,
            }
        } else {
            self.run_single_stream().await
        };

        self.finish(res).await;
        // Keep the server's file date (Options › Advanced).
        if self.settings.keep_server_date && self.status() == DownloadStatus::Completed {
            if let Some(t) = server_date.as_deref().and_then(|s| chrono::DateTime::parse_from_rfc2822(s).ok()) {
                let when = std::time::SystemTime::from(t);
                if let Ok(f) = std::fs::OpenOptions::new().write(true).open(self.destination()) {
                    let _ = f.set_modified(when);
                }
            }
        }
        Ok(())
    }

    /// Records how a run ended (status, error message, leftover temp file) and tells listeners.
    async fn finish(&self, res: Result<()>) {
        match res {
            Ok(_) => {
                if !self.stop_requested.load(Ordering::SeqCst) {
                    *self.status.write() = DownloadStatus::Completed;
                    info!("Download #{} successfully completed", self.id);
                }
            }
            Err(e) => {
                if !self.stop_requested.load(Ordering::SeqCst) {
                    *self.error_message.write() = Some(e.to_string());
                    *self.status.write() = DownloadStatus::Error;
                    error!("Download #{} failed: {}", self.id, e);
                    // Nothing arrived (e.g. 404): don't leave an empty temp file behind.
                    let temp = self.temp_path();
                    if tokio::fs::metadata(&temp).await.is_ok_and(|m| m.len() == 0) {
                        let _ = tokio::fs::remove_file(&temp).await;
                    }
                }
            }
        }

        let _ = self.snapshot_tx.send(self.get_snapshot());
    }

    /// Downloads an HLS stream: picks the best variant, fetches segments in parallel and
    /// writes them in order to one .ts file, then converts it to .mp4 with FFmpeg when
    /// that's installed (unless Options › Files says to keep .ts). Starts over on resume.
    async fn run_hls(&self) -> Result<()> {
        use crate::services::{HlsServiceImpl, HlsServiceTrait};
        let hls = HlsServiceImpl;
        let mut playlist_url = self.url.clone();
        let mut text = self.client.fetch_text(&playlist_url).await?;
        let subtitle_tracks = hls.subtitles(&playlist_url, &text);
        if let Some(variant) = hls.best_variant(&playlist_url, &text) {
            info!("Download #{}: stream variant {}", self.id, variant);
            playlist_url = variant;
            text = self.client.fetch_text(&playlist_url).await?;
        }
        let playlist = hls.media_playlist(&playlist_url, &text)?;
        let urls: Vec<String> = playlist.init.into_iter().chain(playlist.segments).collect();
        let count = urls.len() as u64;
        info!("Download #{}: {} stream segments", self.id, count);

        let temp_path = self.temp_path();
        self.downloaded_bytes.store(0, Ordering::SeqCst);
        if !self.download_segments(urls, &temp_path, 0, count).await? {
            return Ok(()); // paused
        }
        self.total_bytes.store(self.downloaded_bytes.load(Ordering::SeqCst), Ordering::SeqCst);
        self.atomic_finalize(&temp_path).await?;

        if !self.settings.automation.keep_streams_as_ts {
            self.convert_to_mp4().await;
        }
        for (label, url) in subtitle_tracks {
            let parts = async {
                let text = self.client.fetch_text(&url).await?;
                let list = hls.media_playlist(&url, &text)?;
                let mut parts = Vec::new();
                for seg in list.segments {
                    parts.push(self.client.fetch_text(&seg).await?);
                }
                Ok::<_, IdmException>(parts)
            }
            .await;
            match parts {
                Ok(parts) => self.save_subtitle(&label, "vtt", hls.merge_webvtt(&parts)).await,
                Err(e) => warn!("Download #{}: subtitles {} skipped: {}", self.id, label, e),
            }
        }
        Ok(())
    }

    /// Writes `<video name>.<label>.<ext>` next to the finished video. Never fails the download.
    async fn save_subtitle(&self, label: &str, ext: &str, text: String) {
        let dest = self.destination();
        let stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
        let path = free_path(dest.with_file_name(format!("{}.{}.{}", stem, label, ext)));
        match tokio::fs::write(&path, text).await {
            Ok(()) => info!("Download #{}: saved subtitles {}", self.id, path.display()),
            Err(e) => warn!("Download #{}: couldn't save subtitles {}: {}", self.id, path.display(), e),
        }
    }

    /// Downloads segments in parallel (≤ 8 at once, 3 tries each) and writes them in order
    /// to `path`. `done_before` / `total_count` let several tracks share one progress
    /// estimate. Returns false when paused.
    async fn download_segments(&self, urls: Vec<String>, path: &Path, done_before: u64, total_count: u64) -> Result<bool> {
        let mut file = tokio::fs::File::create(path)
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        let mut speed_meter = SpeedMeterServiceImpl::new(self.downloaded_bytes.load(Ordering::SeqCst));
        let parallel = (self.settings.max_segments as usize).clamp(1, 8);
        let client = self.client.clone();
        let mut segments = futures::stream::iter(urls.into_iter().map(move |u| {
            let c = client.clone();
            async move {
                let mut last = None;
                for attempt in 0..3u64 {
                    match c.fetch_bytes(&u).await {
                        Ok(b) => return Ok(b),
                        Err(e) => {
                            last = Some(e);
                            tokio::time::sleep(std::time::Duration::from_millis(500 * (attempt + 1))).await;
                        }
                    }
                }
                Err(last.expect("at least one attempt"))
            }
        }))
        .buffered(parallel);

        let mut done = done_before;
        while let Some(seg) = segments.next().await {
            if self.stop_requested.load(Ordering::Relaxed) {
                return Ok(false);
            }
            let bytes = seg?;
            RateLimiterServiceImpl::global().acquire(bytes.len()).await;
            self.task_limit.take(bytes.len()).await;
            file.write_all(&bytes)
                .await
                .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
            done += 1;
            let total = self.downloaded_bytes.fetch_add(bytes.len() as u64, Ordering::Relaxed) + bytes.len() as u64;
            // Size estimate from the average segment so far.
            self.total_bytes.store(total / done * total_count.max(done), Ordering::Relaxed);
            self.live_speed_bits.store(speed_meter.update(total).to_bits(), Ordering::Relaxed);
            let _ = self.snapshot_tx.send(self.get_snapshot());
        }
        file.flush().await.map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        Ok(true)
    }

    /// Downloads a DASH stream: best video and best audio track, each joined into one
    /// file, then muxed into one .mp4 with FFmpeg (stream copy). Without FFmpeg, a
    /// single track is kept as .mp4 and two tracks as separate video/audio files.
    async fn run_dash(&self) -> Result<()> {
        use crate::services::{DashServiceImpl, DashServiceTrait};
        let xml = self.client.fetch_text(&self.url).await?;
        let plan = DashServiceImpl.plan(&self.url, &xml)?;
        let subtitle_files = plan.subtitles.clone();
        let tracks: Vec<(&str, crate::services::DashTrack)> = [("video", plan.video), ("audio", plan.audio)]
            .into_iter()
            .filter_map(|(k, t)| t.map(|t| (k, t)))
            .collect();
        let total: u64 = tracks.iter().map(|(_, t)| (t.segments.len() + usize::from(t.init.is_some())) as u64).sum();
        info!("Download #{}: DASH, {} track(s), {} segments", self.id, tracks.len(), total);

        self.downloaded_bytes.store(0, Ordering::SeqCst);
        let dest = self.destination();
        let mut parts = Vec::new();
        let mut done = 0u64;
        for (kind, t) in tracks {
            let urls: Vec<String> = t.init.into_iter().chain(t.segments).collect();
            let n = urls.len() as u64;
            let part = dest.with_extension(format!("{}.part", kind));
            if !self.download_segments(urls, &part, done, total).await? {
                return Ok(()); // paused
            }
            done += n;
            parts.push((kind, part));
        }
        self.total_bytes.store(self.downloaded_bytes.load(Ordering::SeqCst), Ordering::SeqCst);

        if parts.len() == 1 {
            let (_, part) = &parts[0];
            tokio::fs::rename(part, &dest).await.map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
            self.save_dash_subtitles(subtitle_files).await;
            return Ok(());
        }
        // Two tracks: mux with FFmpeg, or keep them side by side.
        let (v, a) = (parts[0].1.clone(), parts[1].1.clone());
        let out = dest.clone();
        let ffmpeg_setting = self.settings.ffmpeg_path.clone();
        let muxed = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(ffmpeg_program(&ffmpeg_setting));
            cmd.args(["-y", "-loglevel", "error", "-i"]).arg(&v).arg("-i").arg(&a).args(["-c", "copy"]).arg(&out);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.status().map(|s| s.success()).unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        if muxed && dest.is_file() {
            let _ = tokio::fs::remove_file(&parts[0].1).await;
            let _ = tokio::fs::remove_file(&parts[1].1).await;
            info!("Download #{}: video and audio joined", self.id);
        } else {
            let stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "video".into());
            let dir = dest.parent().map(Path::to_path_buf).unwrap_or_default();
            let video = free_path(dir.join(format!("{}.video.mp4", stem)));
            let audio = free_path(dir.join(format!("{}.audio.m4a", stem)));
            tokio::fs::rename(&parts[0].1, &video).await.map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
            tokio::fs::rename(&parts[1].1, &audio).await.map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
            self.set_destination(video);
            info!("Download #{}: FFmpeg not found; kept separate video and audio files", self.id);
        }
        self.save_dash_subtitles(subtitle_files).await;
        Ok(())
    }

    async fn save_dash_subtitles(&self, files: Vec<(String, String, String)>) {
        for (label, ext, url) in files {
            match self.client.fetch_text(&url).await {
                Ok(text) => self.save_subtitle(&label, &ext, text).await,
                Err(e) => warn!("Download #{}: subtitles {} skipped: {}", self.id, label, e),
            }
        }
    }

    /// Pages on video sites, through yt-dlp. Gets missing helper programs first, and tries again
    /// when a new run or a newer yt-dlp can help.
    async fn run_video_site(&self) -> Result<()> {
        use crate::services::r#impl::video_site_service_impl::{after_failure, explain, is_placeholder_stem, AfterFailure};
        use crate::services::VideoSiteServiceImpl;
        const TRIES: u32 = 3;
        let unsupported = |m: String| IdmException::Download(DownloadException::Unsupported(m));
        // yt-dlp unpacks itself first; on a full disk that fails with a cryptic message.
        self.check_space(100 * 1024 * 1024)?;
        match self.unless_stopped(VideoSiteServiceImpl::get_ready(&self.settings.ffmpeg_path)).await {
            None => return Ok(()), // paused
            Some(r) => r.map_err(unsupported)?,
        }
        // Name chosen in the Link Grabber or found by an earlier run, else the video's title.
        let dest = self.destination();
        let folder = dest.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut stem = dest.file_stem().map(|s| s.to_string_lossy().into_owned()).filter(|s| !s.is_empty() && !is_placeholder_stem(s));
        let mut replaces: Option<PathBuf> = None;
        let mut tries = 1;
        let file = loop {
            match self.video_once(&folder, stem.as_deref()).await? {
                VideoRun::Stopped => return Ok(()),
                VideoRun::Saved(file) => break file,
                VideoRun::NameTaken(file) => {
                    // yt-dlp would keep the old file and call that a success.
                    if let (Some(dir), Some(old)) = (file.parent(), file.file_stem()) {
                        self.remove_marked_files(dir, &old.to_string_lossy()); // it may have started
                    }
                    stem = Some(self.free_stem(&file));
                    if self.settings.if_file_exists == crate::constants::FileExistsAction::Overwrite && file.exists() {
                        replaces = Some(file);
                    }
                }
                VideoRun::Failed(error) => {
                    // The usual reason joining fails.
                    self.check_space(self.total_bytes.load(Ordering::Relaxed))?;
                    let again = tries < TRIES
                        && match after_failure(&error) {
                            AfterFailure::GiveUp => false,
                            AfterFailure::TryAgain => true,
                            AfterFailure::Update => match self.unless_stopped(VideoSiteServiceImpl::update_yt_dlp()).await {
                                None => return Ok(()),
                                Some(updated) => updated,
                            },
                        };
                    if !again {
                        return Err(unsupported(explain(&error)));
                    }
                    warn!("Download #{}: {} (try {} of {})", self.id, error.trim(), tries, TRIES);
                    if self.unless_stopped(tokio::time::sleep(std::time::Duration::from_secs(tries as u64 * 2))).await.is_none() {
                        return Ok(());
                    }
                    tries += 1;
                }
            }
        };
        let file = match replaces.filter(|old| old.extension() == file.extension()) {
            Some(old) => {
                std::fs::rename(&file, &old).map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
                old
            }
            None => file,
        };
        let size = std::fs::metadata(&file).map(|m| m.len()).unwrap_or(0);
        self.downloaded_bytes.store(size, Ordering::SeqCst);
        self.total_bytes.store(size, Ordering::SeqCst);
        info!("Download #{}: video saved as {}", self.id, file.display());
        self.set_destination(file);
        self.release_names();
        Ok(())
    }

    /// Waits for `work`, or gives up on it (`None`) when the download is paused or removed.
    async fn unless_stopped<T>(&self, work: impl Future<Output = T>) -> Option<T> {
        let stopped = async {
            while !self.stop_requested.load(Ordering::Relaxed) {
                tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            }
        };
        tokio::select! {
            r = work => Some(r),
            _ = stopped => None,
        }
    }

    /// True when no file (`exists`) and no other download has this name; it then belongs to this one.
    fn claim_name(&self, file: &Path, exists: bool) -> bool {
        let mut names = VIDEO_NAMES.lock();
        match names.get(file) {
            Some(owner) => *owner == self.id,
            None if exists => false,
            None => {
                names.insert(file.to_path_buf(), self.id);
                true
            }
        }
    }

    fn release_names(&self) {
        let dest = self.destination();
        VIDEO_NAMES.lock().retain(|file, owner| *owner != self.id || file.parent() != dest.parent());
    }

    /// "Title (2)", "Title (3)", …: the first one that is free next to `file`.
    fn free_stem(&self, file: &Path) -> String {
        let stem = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = file.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
        (2..)
            .map(|n| format!("{stem} ({n})"))
            .find(|s| {
                let file = file.with_file_name(format!("{s}.{ext}"));
                !file.exists() && self.claim_name(&file, false)
            })
            .expect("unbounded range")
    }

    /// Runs yt-dlp once and shows its progress.
    async fn video_once(&self, folder: &Path, stem: Option<&str>) -> Result<VideoRun> {
        use crate::services::r#impl::video_site_service_impl::{audio_mark, download_args, is_youtube, parse_line, VideoLine, VideoRequest};
        use crate::services::VideoSiteServiceImpl;
        use tokio::io::AsyncBufReadExt;
        let unsupported = |m: String| IdmException::Download(DownloadException::Unsupported(m));
        let choice = self.video_choice();
        // The stricter of the limit for everything and this download's own.
        let limit = [RateLimiterServiceImpl::global().limit(), self.task_limit.get()].into_iter().filter(|l| *l > 0).min().unwrap_or(0);
        let mut cmd = VideoSiteServiceImpl::command_for(&self.url).await.map_err(unsupported)?;
        cmd.args(download_args(&VideoRequest { settings: &self.settings, choice, youtube: is_youtube(&self.url), details: self.client.request_details(), limit, stem, folder, id: self.id }))
            .arg("--")
            .arg(&self.url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        // The finished name of a sound download, which is made under a marked one.
        let mark = audio_mark(self.id);
        let final_name = |file: PathBuf| match file.file_name().map(|n| n.to_string_lossy().into_owned()) {
            Some(n) if choice.format.is_audio() => match n.rsplit_once(&mark) {
                Some((stem, ext)) => file.with_file_name(format!("{stem}{ext}")),
                None => file,
            },
            _ => file,
        };
        // A short video can be finished before its name is read here, so what counts as an older
        // file is what was there at the start.
        let before: std::collections::HashSet<String> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
        // Dropped on every early return below, which ends yt-dlp and FFmpeg.
        let (mut child, tree) = crate::services::ProcessTree::spawn(&mut cmd).map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let errors = tokio::spawn(async move {
            let mut lines = tokio::io::BufReader::new(stderr).lines();
            let mut last = String::new();
            while let Ok(Some(l)) = lines.next_line().await {
                if l.contains("ERROR") {
                    last = l;
                }
            }
            last
        });
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        // yt-dlp reports each part (video, audio) from zero; add finished parts up.
        let (mut base, mut last_done, mut last_total, mut whole) = (0u64, 0u64, 0u64, 0u64);
        let mut file: Option<PathBuf> = None;
        loop {
            if self.stop_requested.load(Ordering::Relaxed) {
                drop(tree);
                let _ = child.wait().await; // its files are closed from here on
                return Ok(VideoRun::Stopped);
            }
            let line = match tokio::time::timeout(std::time::Duration::from_millis(300), lines.next_line()).await {
                Err(_) => continue,
                Ok(Ok(Some(l))) => l,
                Ok(_) => break,
            };
            match parse_line(&line, choice.format) {
                Some(VideoLine::Info { videos, .. }) if videos > 1 => {
                    return Err(unsupported(format!("This link is a playlist with {videos} videos. Open it in the Link Grabber to choose which ones to save.")));
                }
                Some(VideoLine::Info { size, file: name, .. }) => {
                    let name = final_name(name);
                    let exists = name.file_name().is_some_and(|n| before.contains(&n.to_string_lossy().to_lowercase()));
                    if !self.claim_name(&name, exists) {
                        drop(tree);
                        let _ = child.wait().await;
                        return Ok(VideoRun::NameTaken(name));
                    }
                    if let Some(size) = size {
                        // The parts stay until they are joined, so the video needs its size twice.
                        self.check_space(size.saturating_mul(2))?;
                        whole = size;
                        self.total_bytes.store(size, Ordering::Relaxed);
                    }
                    self.set_destination(name); // also shows the title in the list
                }
                Some(VideoLine::Saved(path)) => file = Some(path),
                Some(VideoLine::Progress(p)) => {
                    if p.downloaded < last_done {
                        base += last_total.max(last_done);
                        last_total = 0;
                    }
                    last_done = p.downloaded;
                    let total = p.total.unwrap_or(0);
                    if total > last_total {
                        self.check_space(total.saturating_sub(p.downloaded).saturating_add(total))?;
                    }
                    last_total = total;
                    self.downloaded_bytes.store(base + p.downloaded, Ordering::Relaxed);
                    // 0 while the site doesn't say how much there is.
                    self.total_bytes.store(whole.max(if total > 0 { base + total } else { 0 }), Ordering::Relaxed);
                    self.live_speed_bits.store(p.speed.to_bits(), Ordering::Relaxed);
                    let _ = self.snapshot_tx.send(self.get_snapshot());
                }
                None => {}
            }
        }
        let status = child.wait().await.map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        tree.finished();
        self.live_speed_bits.store(0f64.to_bits(), Ordering::Relaxed);
        let last_error = errors.await.unwrap_or_default();
        if !status.success() {
            return Ok(VideoRun::Failed(last_error));
        }
        match file.filter(|f| f.is_file()) {
            Some(f) => {
                let mut name = final_name(f.clone());
                if name != f {
                    if name.exists() {
                        name = name.with_file_name(format!("{}.{}", self.free_stem(&name), choice.format.ext()));
                    }
                    std::fs::rename(&f, &name).map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
                }
                Ok(VideoRun::Saved(name))
            }
            None => Err(unsupported("yt-dlp finished but no file was saved".into())),
        }
    }

    /// FFmpeg stream copy .ts -> .mp4 (no re-encoding). Keeps the .ts if FFmpeg is missing
    /// or fails.
    async fn convert_to_mp4(&self) {
        let ffmpeg_setting = self.settings.ffmpeg_path.clone();
        let ts = self.destination();
        // Never overwrite a file that is already there (e.g. another video.mp4).
        let mp4 = free_path(ts.with_extension("mp4"));
        let (src, dst) = (ts.clone(), mp4.clone());
        let ok = tokio::task::spawn_blocking(move || {
            let mut cmd = std::process::Command::new(ffmpeg_program(&ffmpeg_setting));
            cmd.args(["-y", "-loglevel", "error", "-i"]).arg(&src).args(["-c", "copy"]).arg(&dst);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            cmd.status().map(|s| s.success()).unwrap_or(false)
        })
        .await
        .unwrap_or(false);
        if ok && mp4.is_file() {
            let _ = tokio::fs::remove_file(&ts).await;
            self.set_destination(mp4);
            info!("Download #{}: converted to .mp4", self.id);
        } else {
            let _ = tokio::fs::remove_file(&mp4).await;
            info!("Download #{}: kept .ts (FFmpeg not found or conversion failed)", self.id);
        }
    }


    async fn run_segmented(&self, total_bytes: u64) -> Result<()> {
        let temp_path = self.temp_path();
        let mut worker_count = (self.settings.max_segments as usize).clamp(MIN_CONNECTIONS, MAX_CONNECTIONS);
        // Per-server limit from Options › Connection.
        if let Some(host) = url::Url::parse(&self.active_url()).ok().and_then(|u| u.host_str().map(str::to_string)) {
            if let Some(limit) = self.settings.server_limits.iter().find(|l| l.matches(&host)) {
                worker_count = worker_count.min((limit.max_connections as usize).max(1));
            }
        }

        // Pre-sized temps always report total_bytes, so resume needs the saved segment map.
        // A missing or differently sized temp means start the layout over.
        let existing_len = tokio::fs::metadata(&temp_path).await.map(|m| m.len()).unwrap_or(0);
        let can_resume = existing_len == total_bytes;

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&temp_path)
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;

        file.set_len(total_bytes)
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        let file_shared = Arc::new(tokio::sync::Mutex::new(file));

        let saved = if can_resume {
            self.live_segments.read().clone()
        } else {
            Vec::new()
        };
        let scheduler = Arc::new(parking_lot::Mutex::new(
            SchedulerServiceImpl::from_saved(total_bytes, saved)
                .unwrap_or_else(|| SchedulerServiceImpl::new(total_bytes, worker_count)),
        ));
        let already: u64 = scheduler
            .lock()
            .segments
            .iter()
            .map(|s| s.downloaded_bytes.min(s.total_bytes()))
            .sum();
        self.downloaded_bytes.store(already, Ordering::SeqCst);

        let mut speed_meter = SpeedMeterServiceImpl::new(already);
        // Connections are spread over the address that answered and every mirror that
        // reports the same size and supports ranges.
        let mut sources = vec![self.active_url()];
        for m in self.mirrors() {
            if sources.contains(&m) {
                continue;
            }
            match self.client.probe(&m).await {
                Ok(c) if c.is_segmented_download_supported() && c.content_length == Some(total_bytes) => sources.push(m),
                Ok(_) => warn!("Download #{}: mirror {} has a different size or no ranges; not used", self.id, m),
                Err(e) => warn!("Download #{}: mirror {} unavailable: {}", self.id, m, e),
            }
        }
        if sources.len() > 1 {
            info!("Download #{}: {} sources", self.id, sources.len());
        }
        let mut worker_handles = Vec::new();
        // Set when the server keeps refusing ranges; ends the download with that error.
        let fatal: Arc<parking_lot::Mutex<Option<IdmException>>> = Arc::new(parking_lot::Mutex::new(None));
        let max_failures = (self.settings.max_retries as usize).max(3);

        for worker_id in 0..worker_count {
            let fatal_clone = Arc::clone(&fatal);
            let scheduler_clone = Arc::clone(&scheduler);
            let client_clone = self.client.clone();
            let main_url = sources[0].clone();
            let mut url_clone = sources[worker_id % sources.len()].clone();
            let file_clone = Arc::clone(&file_shared);
            let stop_flag = Arc::clone(&self.stop_requested);
            let downloaded_clone = Arc::clone(&self.downloaded_bytes);
            let task_limit = Arc::clone(&self.task_limit);
            let expected_total = total_bytes;

            worker_handles.push(crate::services::spawn(async move {
                let mut failures = 0usize;
                while !stop_flag.load(Ordering::Relaxed) && fatal_clone.lock().is_none() {
                    let work = {
                        let mut sched = scheduler_clone.lock();
                        sched.request_work()
                    };

                    let work = match work {
                        Some(w) => w,
                        None => break,
                    };

                    let range_stream_res = client_clone
                        .stream_range(&url_clone, work.resume_offset, work.end_offset, expected_total)
                        .await;

                    let mut stream = match range_stream_res {
                        Ok(s) => {
                            failures = 0;
                            s
                        }
                        Err(e) => {
                            warn!("Worker #{} range request failed: {}", worker_id, e);
                            scheduler_clone.lock().release(work.segment_id);
                            if url_clone != main_url {
                                // A mirror failed: continue on the address that worked.
                                url_clone = main_url.clone();
                            }
                            failures += 1;
                            // A busy server (429 / 503) gets longer and longer pauses (up to 5 min).
                            let busy = matches!(&e, IdmException::Network(crate::exception::NetworkException::HttpStatus { code: 429 | 503, .. }));
                            if failures >= max_failures + if busy { 4 } else { 0 } {
                                fatal_clone.lock().get_or_insert(e);
                                break;
                            }
                            let pause = if busy { std::time::Duration::from_secs((30 * failures as u64).min(300)) } else { WORKER_RETRY_DELAY };
                            tokio::time::sleep(pause).await;
                            continue;
                        }
                    };

                    let mut current_offset = work.resume_offset;
                    while let Some(chunk_res) = stream.next().await {
                        if stop_flag.load(Ordering::Relaxed) {
                            return;
                        }

                        match chunk_res {
                            Ok(chunk) => {
                                // Another worker may have stolen the back of this segment;
                                // never write past its current end.
                                let Some(end) = scheduler_clone.lock().segment_end(work.segment_id) else {
                                    break;
                                };
                                if current_offset > end {
                                    break;
                                }
                                let allowed = (end - current_offset + 1).min(chunk.len() as u64) as usize;
                                let data = &chunk[..allowed];
                                let chunk_len = data.len() as u64;
                                RateLimiterServiceImpl::global().acquire(data.len()).await;
                                task_limit.take(data.len()).await;

                                {
                                    let mut f = file_clone.lock().await;
                                    if let Err(e) = f.seek(SeekFrom::Start(current_offset)).await {
                                        error!("File seek failed: {}", e);
                                        fatal_clone.lock().get_or_insert(IdmException::Storage(StorageException::Io(e)));
                                        return;
                                    }
                                    if let Err(e) = f.write_all(data).await {
                                        error!("File write failed: {}", e);
                                        fatal_clone.lock().get_or_insert(IdmException::Storage(StorageException::Io(e)));
                                        return;
                                    }
                                }

                                current_offset += chunk_len;
                                scheduler_clone.lock().record_progress(work.segment_id, chunk_len);
                                downloaded_clone.fetch_add(chunk_len, Ordering::Relaxed);
                                if current_offset > end {
                                    break; // segment (or its shortened part) is done
                                }
                            }
                            Err(e) => {
                                warn!("Error reading stream chunk in worker #{}: {}", worker_id, e);
                                break;
                            }
                        }
                    }
                    // Stream ended or broke: let any worker pick up whatever is left.
                    scheduler_clone.lock().release(work.segment_id);
                }
            }));
        }

        while !self.stop_requested.load(Ordering::Relaxed) {
            let is_done = scheduler.lock().is_all_completed();
            let downloaded = self.downloaded_bytes.load(Ordering::Relaxed);
            let speed = speed_meter.update(downloaded);
            self.live_speed_bits.store(speed.to_bits(), Ordering::Relaxed);
            *self.live_segments.write() = scheduler.lock().get_segments();

            let snap = self.get_snapshot();
            let _ = self.snapshot_tx.send(snap);

            if is_done || fatal.lock().is_some() || worker_handles.iter().all(|h| h.is_finished()) {
                break;
            }
            tokio::time::sleep(PROGRESS_POLL_INTERVAL).await;
        }

        for handle in worker_handles {
            let _ = handle.await;
        }

        *self.live_segments.write() = scheduler.lock().get_segments();
        let _ = self.snapshot_tx.send(self.get_snapshot());

        if self.stop_requested.load(Ordering::SeqCst) {
            return Ok(());
        }
        if let Some(err) = fatal.lock().take() {
            return Err(err);
        }
        if !scheduler.lock().is_all_completed() {
            return Err(IdmException::Network(NetworkException::TransferInterrupted(format!(
                "only {} of {} bytes arrived",
                self.downloaded_bytes.load(Ordering::SeqCst),
                total_bytes
            ))));
        }

        file_shared
            .lock()
            .await
            .flush()
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        let final_size = tokio::fs::metadata(&temp_path)
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?
            .len();
        if final_size != total_bytes {
            return Err(IdmException::Download(DownloadException::ChecksumMismatch {
                expected: format!("{} bytes", total_bytes),
                actual: format!("{} bytes", final_size),
            }));
        }

        self.atomic_finalize(&temp_path).await?;
        Ok(())
    }

    async fn run_single_stream(&self) -> Result<()> {
        let temp_path = self.temp_path();
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&temp_path)
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;

        let mut resume_offset = file.metadata().await.map(|m| m.len()).unwrap_or(0);
        let known = self.total_bytes.load(Ordering::SeqCst);
        let expected_total = (known > 0).then_some(known);
        let (expected_len, mut stream) = match self.client.stream_full(&self.active_url(), resume_offset, expected_total).await {
            Err(IdmException::Network(NetworkException::RangeNotSupported(_))) if resume_offset > 0 => {
                // The server can't resume: start over instead of appending wrong bytes.
                warn!("Download #{}: server can't resume, restarting from the beginning", self.id);
                file.set_len(0).await.map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
                resume_offset = 0;
                self.client.stream_full(&self.active_url(), 0, expected_total).await?
            }
            other => other?,
        };

        file.seek(SeekFrom::Start(resume_offset))
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        self.downloaded_bytes.store(resume_offset, Ordering::SeqCst);

        let mut speed_meter = SpeedMeterServiceImpl::new(resume_offset);

        while let Some(chunk_res) = stream.next().await {
            if self.stop_requested.load(Ordering::Relaxed) {
                return Ok(());
            }

            let chunk = chunk_res?;
            RateLimiterServiceImpl::global().acquire(chunk.len()).await;
            self.task_limit.take(chunk.len()).await;
            file.write_all(&chunk)
                .await
                .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
            let new_total = self.downloaded_bytes.fetch_add(chunk.len() as u64, Ordering::Relaxed) + chunk.len() as u64;

            let speed = speed_meter.update(new_total);
            self.live_speed_bits.store(speed.to_bits(), Ordering::Relaxed);
            let snap = self.get_snapshot();
            let _ = self.snapshot_tx.send(snap);
        }

        file.flush()
            .await
            .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        // Never call it complete if the server stopped early.
        if let Some(len) = expected_len {
            let got = self.downloaded_bytes.load(Ordering::SeqCst);
            if got != resume_offset + len {
                return Err(IdmException::Network(NetworkException::TransferInterrupted(format!(
                    "received {} of {} bytes",
                    got,
                    resume_offset + len
                ))));
            }
        }
        self.atomic_finalize(&temp_path).await?;
        Ok(())
    }

    async fn atomic_finalize(&self, temp_path: &Path) -> Result<()> {
        let backup_path = self.destination().with_extension("previous");
        let had_dest = self.destination().exists();

        if had_dest {
            let _ = tokio::fs::remove_file(&backup_path).await;
            tokio::fs::rename(self.destination(), &backup_path)
                .await
                .map_err(|e| IdmException::Storage(StorageException::Io(e)))?;
        }

        if let Err(e) = tokio::fs::rename(temp_path, self.destination()).await {
            if had_dest {
                let _ = tokio::fs::rename(&backup_path, self.destination()).await;
            }
            return Err(IdmException::Storage(StorageException::Io(e)));
        }

        if had_dest {
            let _ = tokio::fs::remove_file(&backup_path).await;
        }

        Ok(())
    }
}

impl DownloadServiceTrait for DownloadServiceImpl {
    fn subscribe(&self) -> broadcast::Receiver<DownloadSnapshot> {
        self.subscribe()
    }

    fn get_snapshot(&self) -> DownloadSnapshot {
        self.get_snapshot()
    }

    fn pause(&self) {
        self.pause();
    }

    fn resume(&self) {
        self.resume();
    }

    fn run(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(self.run())
    }
}

/// `path` if nothing is there yet, otherwise "name (2).ext", "name (3).ext", ….
fn free_path(path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    (2..)
        .map(|n| dir.join(format!("{} ({}){}", stem, n, ext)))
        .find(|p| !p.exists())
        .expect("unbounded range")
}

#[cfg(test)]
mod mirror_tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::Ordering;
    use std::sync::Arc;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Tiny HTTP/1.1 server: `/a/f` and `/b/f` serve `data` with ranges, anything else
    /// is 404. Counts GET requests per path.
    async fn serve(data: Arc<Vec<u8>>) -> (String, Arc<parking_lot::Mutex<HashMap<String, usize>>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(parking_lot::Mutex::new(HashMap::new()));
        let hits2 = Arc::clone(&hits);
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let data = Arc::clone(&data);
                let hits = Arc::clone(&hits2);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut first = req.lines().next().unwrap_or("").split(' ');
                    let (method, path) = (first.next().unwrap_or(""), first.next().unwrap_or("").to_string());
                    if path != "/a/f" && path != "/b/f" {
                        let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let len = data.len() as u64;
                    let range = req
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string))
                        .and_then(|r| {
                            let (s, e) = r.trim().split_once('-')?;
                            let s: u64 = s.parse().ok()?;
                            let e: u64 = if e.is_empty() { len - 1 } else { e.parse::<u64>().ok()?.min(len - 1) };
                            Some((s, e))
                        });
                    if method == "GET" {
                        *hits.lock().entry(path.clone()).or_insert(0) += 1;
                    }
                    let (status, body, extra) = match range {
                        Some((s, e)) => ("206 Partial Content", &data[s as usize..=e as usize], format!("Content-Range: bytes {}-{}/{}\r\n", s, e, len)),
                        None => ("200 OK", &data[..], String::new()),
                    };
                    let head = format!(
                        "HTTP/1.1 {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{}Connection: close\r\n\r\n",
                        status,
                        body.len(),
                        extra
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = sock.write_all(body).await;
                    }
                });
            }
        });
        (base, hits)
    }

    async fn download(url: String, mirrors: Vec<String>, name: &str) -> (Result<()>, Vec<u8>, DownloadStatus) {
        let dir = std::env::temp_dir().join(format!("idr_mirror_{}_{}", name, std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("f.bin");
        let settings = Settings { max_segments: 4, ..Settings::default() };
        let task = DownloadServiceImpl::new(1, url, dest.clone(), settings).unwrap();
        task.set_mirrors(mirrors);
        let res = task.run().await;
        let bytes = std::fs::read(&dest).unwrap_or_default();
        let status = *task.status.read();
        let _ = std::fs::remove_dir_all(&dir);
        (res, bytes, status)
    }

    fn data() -> Arc<Vec<u8>> {
        Arc::new((0..6_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect())
    }

    #[tokio::test]
    async fn spreads_connections_over_mirrors() {
        let data = data();
        let (base, hits) = serve(Arc::clone(&data)).await;
        let (res, bytes, status) = download(format!("{}/a/f", base), vec![format!("{}/b/f", base)], "spread").await;
        assert!(res.is_ok(), "{:?}", res);
        assert_eq!(status, DownloadStatus::Completed);
        assert!(bytes == *data, "file differs from the source");
        let h = hits.lock();
        assert!(h.get("/a/f").copied().unwrap_or(0) > 0 && h.get("/b/f").copied().unwrap_or(0) > 0, "{:?}", *h);
    }

    #[tokio::test]
    async fn falls_back_to_a_mirror() {
        let data = data();
        let (base, _) = serve(Arc::clone(&data)).await;
        let (res, bytes, status) = download(format!("{}/dead/f", base), vec![format!("{}/b/f", base)], "fallback").await;
        assert!(res.is_ok(), "{:?}", res);
        assert_eq!(status, DownloadStatus::Completed);
        assert!(bytes == *data, "file differs from the source");
    }

    #[tokio::test]
    async fn pause_and_resume_keeps_partial_bytes() {
        let data = data();
        let (base, _) = serve(Arc::clone(&data)).await;
        let dir = std::env::temp_dir().join(format!("idr_resume_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("f.bin");
        let settings = Settings { max_segments: 4, ..Settings::default() };
        let task = Arc::new(DownloadServiceImpl::new(1, format!("{}/a/f", base), dest.clone(), settings).unwrap());
        task.task_limit.set(400 * 1024);
        let running = Arc::clone(&task);
        let handle = tokio::spawn(async move { running.run().await });
        let mut mid = 0u64;
        for _ in 0..200 {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            mid = task.downloaded_bytes.load(Ordering::SeqCst);
            if mid > 200_000 {
                break;
            }
        }
        assert!(mid > 0, "download never started");
        task.pause();
        let first = handle.await.expect("join").expect("first run");
        let _ = first;
        assert_ne!(*task.status.read(), DownloadStatus::Completed);
        let paused_at = task.downloaded_bytes.load(Ordering::SeqCst);
        assert!(paused_at > 0, "pause lost progress");
        task.resume();
        task.run().await.expect("resume");
        assert_eq!(*task.status.read(), DownloadStatus::Completed);
        let bytes = std::fs::read(&dest).unwrap_or_default();
        assert!(bytes == *data, "resumed file differs from the source");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Server that answers 206 with the requested range but a different /total.
    async fn serve_wrong_total(data: Arc<Vec<u8>>, pretend: u64) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                let data = Arc::clone(&data);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let mut first = req.lines().next().unwrap_or("").split(' ');
                    let (method, _path) = (first.next().unwrap_or(""), first.next().unwrap_or("").to_string());
                    let len = data.len() as u64;
                    let range = req
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("range: bytes=").map(str::to_string))
                        .and_then(|r| {
                            let (s, e) = r.trim().split_once('-')?;
                            let s: u64 = s.parse().ok()?;
                            let e: u64 = if e.is_empty() { len - 1 } else { e.parse::<u64>().ok()?.min(len - 1) };
                            Some((s, e))
                        });
                    let (status, body, extra) = match range {
                        Some((s, e)) => (
                            "206 Partial Content",
                            &data[s as usize..=e as usize],
                            format!("Content-Range: bytes {}-{}/{}\r\n", s, e, pretend),
                        ),
                        None => ("200 OK", &data[..], format!("Content-Length: {}\r\nAccept-Ranges: bytes\r\n", len)),
                    };
                    let head = format!(
                        "HTTP/1.1 {}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\n{}Connection: close\r\n\r\n",
                        status,
                        body.len(),
                        extra
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    if method != "HEAD" {
                        let _ = sock.write_all(body).await;
                    }
                });
            }
        });
        base
    }

    #[tokio::test]
    async fn rejects_content_range_total_change() {
        let data = data();
        let pretend = data.len() as u64 + 1_000_000;
        let base = serve_wrong_total(Arc::clone(&data), pretend).await;
        let (res, bytes, status) = download(format!("{}/a/f", base), vec![], "wrong_total").await;
        assert!(res.is_err() || status == DownloadStatus::Error, "grew file was accepted: {:?}", res);
        assert_ne!(status, DownloadStatus::Completed);
        assert!(bytes != *data, "must not publish a file when Content-Range total changed");
    }
}

#[cfg(test)]
mod hls_tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn serve_hls(seg0: &'static [u8], seg1: &'static [u8]) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req.lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("");
                    let (body, ctype): (&[u8], &str) = match path {
                        "/master.m3u8" => (
                            b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nindex.m3u8\n",
                            "application/vnd.apple.mpegurl",
                        ),
                        "/index.m3u8" => (
                            b"#EXTM3U\n#EXT-X-TARGETDURATION:1\n#EXTINF:1.0,\nseg0.ts\n#EXTINF:1.0,\nseg1.ts\n#EXT-X-ENDLIST\n",
                            "application/vnd.apple.mpegurl",
                        ),
                        "/seg0.ts" => (seg0, "video/mp2t"),
                        "/seg1.ts" => (seg1, "video/mp2t"),
                        _ => {
                            let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                            return;
                        }
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        ctype,
                        body.len()
                    );
                    let _ = sock.write_all(head.as_bytes()).await;
                    if !req.starts_with("HEAD ") {
                        let _ = sock.write_all(body).await;
                    }
                });
            }
        });
        base
    }

    #[tokio::test]
    async fn downloads_local_hls_segments_in_order() {
        let base = serve_hls(b"TSSEG0", b"TSSEG1").await;
        let dir = std::env::temp_dir().join(format!("idr_hls_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("stream.ts");
        let mut settings = Settings::default();
        settings.automation.keep_streams_as_ts = true;
        let task = DownloadServiceImpl::new(42, format!("{}/master.m3u8", base), dest.clone(), settings).unwrap();
        let res = task.run().await;
        let bytes = std::fs::read(&dest).unwrap_or_default();
        let status = *task.status.read();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(res.is_ok(), "{:?}", res);
        assert_eq!(status, DownloadStatus::Completed);
        assert_eq!(bytes, b"TSSEG0TSSEG1");
    }
}

/// True for a file yt-dlp leaves behind when `<stem>.<ext>` isn't finished.
fn is_yt_dlp_part(stem: &str, file: &str) -> bool {
    let Some(rest) = file.strip_prefix(stem).and_then(|r| r.strip_prefix('.')) else { return false };
    let first = rest.split('.').next().unwrap_or("");
    let stream = first.strip_prefix('f').is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()));
    rest.ends_with(".part") || rest.ends_with(".ytdl") || (rest.contains('.') && (first == "temp" || stream))
}

/// FFmpeg to run: the path set in Options › Advanced, the copy next to ride.exe (shipped
/// like the libtorrent DLLs), the one Get FFmpeg saved, the WinGet install, or PATH.
pub fn ffmpeg_program(setting: &str) -> String {
    if !setting.trim().is_empty() {
        return setting.trim().to_string();
    }
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join(exe)));
    let own = crate::config::Config::app_data_dir().join("tools").join(exe);
    for p in beside.into_iter().chain([own]) {
        if p.is_file() {
            return p.to_string_lossy().into_owned();
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let winget = PathBuf::from(local).join("Microsoft").join("WinGet").join("Links").join(exe);
        if winget.is_file() {
            return winget.to_string_lossy().into_owned();
        }
    }
    "ffmpeg".to_string()
}

#[cfg(test)]
mod task_limit_tests {
    use super::{is_yt_dlp_part, TaskLimiter};

    #[test]
    fn recognises_yt_dlp_leftovers() {
        for f in ["My clip.f137.mp4", "My clip.f251-1.webm", "My clip.temp.mp4", "My clip.mp4.part", "My clip.f137.mp4.part", "My clip.f137.mp4.ytdl"] {
            assert!(is_yt_dlp_part("My clip", f), "{f}");
        }
        for f in ["My clip.mp4", "My clip.en.vtt", "My clip.final.mp4", "My clip.ride-12.webm", "My clip 2.f137.mp4", "Other.mp4.part"] {
            assert!(!is_yt_dlp_part("My clip", f), "{f}");
        }
    }

    #[tokio::test]
    async fn limits_one_download() {
        let l = TaskLimiter::default();
        l.set(100 * 1024); // 100 KB/s
        let start = std::time::Instant::now();
        for _ in 0..6 {
            l.take(25 * 1024).await; // 150 KB in total
        }
        let secs = start.elapsed().as_secs_f64();
        assert!(secs >= 1.2, "150 KB at 100 KB/s took only {secs:.2}s");
        let free = TaskLimiter::default();
        let t = std::time::Instant::now();
        free.take(10_000_000).await;
        assert!(t.elapsed().as_millis() < 50, "no limit means no waiting");
    }
}
