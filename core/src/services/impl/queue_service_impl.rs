use crate::config::Settings;
use crate::exception::{DatabaseException, Result};
use crate::model::{SegmentItem, TagItem};
use crate::model::{DownloadId, DownloadItem, DownloadStatus};
use crate::services::DownloadSnapshot;
use crate::services::QueueServiceTrait;
use crate::services::DownloadServiceImpl;
use crate::config::TorrentSettings;
use crate::constants::FileExistsAction;
use crate::services::RateLimiterServiceImpl;
use crate::services::{TorrentDetails, TorrentServiceImpl};
use crate::services::TorrentStatus;
use parking_lot::RwLock;
use diesel::sqlite::SqliteConnection;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tokio::sync::broadcast;
use tracing::info;
use crate::services::*;

pub(crate) fn priorities_path() -> PathBuf {
    crate::config::Config::app_data_dir().join("priorities.json")
}

/// Per-download speed limits (KB/s).
pub(crate) fn limits_path() -> PathBuf {
    crate::config::Config::app_data_dir().join("limits.json")
}

/// Queue order changed with Move up / down / top / bottom.
pub(crate) fn order_path() -> PathBuf {
    crate::config::Config::app_data_dir().join("order.json")
}

/// Folder macros (Add URL, category folders): %server%, %date%, %year%, %month%, %day%,
/// %content_type% (the file's category, e.g. "Video").
pub(crate) fn expand_folder_macros(dir: &str, url: &str, filename: &str) -> String {
    if !dir.contains('%') {
        return dir.to_string();
    }
    let now = chrono::Local::now();
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| "unknown".into());
    let kind = crate::utils::file_category::FileCategory::from_filename(filename).label().to_string();
    dir.replace("%server%", &host)
        .replace("%date%", &now.format("%Y-%m-%d").to_string())
        .replace("%year%", &now.format("%Y").to_string())
        .replace("%month%", &now.format("%m").to_string())
        .replace("%day%", &now.format("%d").to_string())
        .replace("%content_type%", &kind)
}

/// MIME type stored in the downloads table to mark a row as a torrent.
pub const TORRENT_MIME: &str = "application/x-bittorrent";

pub struct QueueServiceImpl {
    conn: Arc<Mutex<SqliteConnection>>,
    tasks: Arc<RwLock<HashMap<DownloadId, ManagedTask>>>,
    torrents: Arc<RwLock<HashMap<DownloadId, TorrentEntry>>>,
    torrent_settings: Arc<RwLock<TorrentSettings>>,
    priorities: Arc<RwLock<HashMap<DownloadId, Priority>>>,
    /// Queued downloads the user asked to start; the queue starts them as slots free up.
    /// Queued downloads not in this set were added with "Download later" and wait.
    ready: Arc<RwLock<std::collections::HashSet<DownloadId>>>,
    settings: Arc<RwLock<Settings>>,
    event_tx: broadcast::Sender<DownloadSnapshot>,
    /// Tags per download, loaded once and written through to the database.
    tags: Arc<RwLock<HashMap<DownloadId, Vec<String>>>>,
    /// Torrent category per download (loaded once, written through).
    categories: Arc<RwLock<HashMap<DownloadId, String>>>,
    /// "Stop after this download": when it finishes, nothing new starts.
    stop_sign: Arc<RwLock<Option<DownloadId>>>,
    /// Skipped downloads: left alone by Resume all and the queue.
    skipped: Arc<RwLock<std::collections::HashSet<DownloadId>>>,
    /// Downloads that were running or waiting when the app last closed.
    unfinished_at_start: RwLock<Vec<DownloadId>>,
    /// Queue position (Move up / down); downloads without one keep their id order.
    order: Arc<RwLock<HashMap<DownloadId, i64>>>,
    /// The user's comment per download (searchable).
    comments: RwLock<HashMap<DownloadId, String>>,
    /// Itself, for listeners that need to start the queue again.
    me: std::sync::OnceLock<std::sync::Weak<Self>>,
    /// Archives none of the saved passwords opened (the UI asks for one).
    password_requests: Arc<RwLock<Vec<(DownloadId, PathBuf)>>>,
}

/// Runs the reconnect command (Options › Link grabber); true when it succeeded.
pub fn run_reconnect_command(cmd: &str) -> bool {
    // "upnp": ask the router itself for a new connection.
    if cmd.trim().eq_ignore_ascii_case("upnp") {
        return match crate::services::r#impl::network_service_impl::upnp_reconnect() {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("UPnP reconnect: {}", e);
                false
            }
        };
    }
    let mut c = if cfg!(windows) {
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").arg(cmd);
        c
    } else {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    };
    c.status().map(|s| s.success()).unwrap_or(false)
}

/// Last automatic reconnect (unix seconds): at most one every 5 minutes.
static LAST_AUTO_RECONNECT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);

impl QueueServiceImpl {
    pub fn new(conn: Arc<Mutex<SqliteConnection>>, settings: Settings) -> Arc<Self> {
        let (event_tx, _) = broadcast::channel(64);
        let mut tag_map: HashMap<DownloadId, Vec<String>> = HashMap::new();
        if let Ok(mut c) = conn.lock() {
            for t in TagItem::all(&mut c).unwrap_or_default() {
                tag_map.entry(t.download_id).or_default().push(t.tag);
            }
        }
        let cat_map = conn
            .lock()
            .ok()
            .and_then(|mut c| crate::model::CategoryItem::all_by_download(&mut c).ok())
            .unwrap_or_default();
        let comment_map = conn
            .lock()
            .ok()
            .and_then(|mut c| crate::model::CommentItem::all_by_download(&mut c).ok())
            .unwrap_or_default();
        let qm = Arc::new(Self {
            order: Arc::new(RwLock::new(
                std::fs::read_to_string(order_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default(),
            )),
            comments: RwLock::new(comment_map),
            me: std::sync::OnceLock::new(),
            password_requests: Arc::new(RwLock::new(Vec::new())),
            categories: Arc::new(RwLock::new(cat_map)),
            stop_sign: Arc::new(RwLock::new(None)),
            skipped: Arc::new(RwLock::new(std::collections::HashSet::new())),
            unfinished_at_start: RwLock::new(Vec::new()),
            tags: Arc::new(RwLock::new(tag_map)),
            conn,
            tasks: Arc::new(RwLock::new(HashMap::new())),
            torrents: Arc::new(RwLock::new(HashMap::new())),
            torrent_settings: Arc::new(RwLock::new(TorrentSettings::load())),
            ready: Arc::new(RwLock::new(std::collections::HashSet::new())),
            priorities: Arc::new(RwLock::new(
                std::fs::read_to_string(priorities_path())
                    .ok()
                    .and_then(|s| serde_json::from_str(&s).ok())
                    .unwrap_or_default(),
            )),
            settings: Arc::new(RwLock::new(settings)),
            event_tx,
        });

        let _ = qm.me.set(Arc::downgrade(&qm));
        RateLimiterServiceImpl::global().set_limit(qm.settings.read().effective_limit_bytes());
        TorrentServiceImpl::apply_settings(&qm.torrent_settings.read());
        TorrentServiceImpl::set_resume_dir(&crate::config::Config::app_data_dir().join("torrents").join("resume"));
        qm.load_history();
        if qm.settings.read().auto_start_on_launch {
            // Options › Advanced: pick up where the last session stopped.
            let ids = qm.unfinished_at_start.read().clone();
            for id in ids {
                qm.resume_download(id);
            }
        }
        {
            // Site grabber projects: scan again when due and add files that aren't in the list.
            let weak = Arc::downgrade(&qm);
            let _ = std::thread::Builder::new().name("grabber-projects".into()).spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(600));
                let Some(qm) = weak.upgrade() else { break };
                let now = chrono::Utc::now().timestamp();
                let due: Vec<(usize, crate::config::GrabberProject)> = qm
                    .settings
                    .read()
                    .grabber_projects
                    .iter()
                    .cloned()
                    .enumerate()
                    .filter(|(_, p)| p.every_hours > 0 && now - p.last_run >= p.every_hours as i64 * 3600)
                    .collect();
                for (i, p) in due {
                    let qm2 = Arc::clone(&qm);
                    crate::services::get_runtime().block_on(async move {
                        let exts = crate::services::GrabberServiceImpl::parse_extensions(&p.extensions);
                        if let Ok(found) = crate::services::GrabberServiceImpl.crawl(&p.url, p.depth, 300, &exts, |_| {}).await {
                            let known: std::collections::HashSet<String> = qm2.tasks.read().values().map(|m| m.task.url.clone()).collect();
                            for link in found.into_iter().filter(|l| !known.contains(l)) {
                                let _ = qm2.add_download(&link, None, true).await;
                            }
                        }
                    });
                    let mut s = qm.settings.write();
                    if let Some(proj) = s.grabber_projects.get_mut(i) {
                        proj.last_run = now;
                    }
                    let snapshot = s.clone();
                    drop(s);
                    let _ = crate::config::Config::load().update(move |cfg| *cfg = snapshot);
                }
            });
        }
        {
            // Options › Advanced: copy the download list every N minutes, keep the last 5.
            let weak = Arc::downgrade(&qm);
            let _ = std::thread::Builder::new().name("list-backup".into()).spawn(move || loop {
                let minutes = match weak.upgrade() {
                    Some(qm) => qm.settings.read().backup_minutes,
                    None => break,
                };
                std::thread::sleep(std::time::Duration::from_secs(60 * minutes.max(1) as u64));
                let Some(qm) = weak.upgrade() else { break };
                if qm.settings.read().backup_minutes > 0 {
                    if let Err(e) = qm.backup_list() {
                        tracing::warn!("Download list backup failed: {}", e);
                    }
                }
            });
        }
        {
            // Scheduler: start/stop at set times; act once everything has finished.
            let weak = Arc::downgrade(&qm);
            std::thread::Builder::new()
                .name("scheduler".into())
                .spawn(move || {
                    let mut last_fired = String::new();
                    let mut armed_when_done = false;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(15));
                        let Some(qm) = weak.upgrade() else { break };
                        qm.scheduler_tick(&mut last_fired, &mut armed_when_done);
                    }
                })
                .ok();
        }
        {
            // Watched folder (Options › Torrent): add .torrent files dropped there.
            let weak = Arc::downgrade(&qm);
            std::thread::Builder::new()
                .name("watch-folder".into())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let Some(qm) = weak.upgrade() else { break };
                    qm.scan_watch_folder();
                    crate::services::StatsServiceTrait::save(crate::services::StatsServiceImpl::global());
                })
                .ok();
        }
        {
            // RSS feeds (Options › RSS): checked every refresh period.
            let weak = Arc::downgrade(&qm);
            std::thread::Builder::new()
                .name("rss".into())
                .spawn(move || {
                    let mut last: Option<std::time::Instant> = None;
                    loop {
                        std::thread::sleep(std::time::Duration::from_secs(30));
                        let Some(qm) = weak.upgrade() else { break };
                        let rss = qm.settings.read().rss.clone();
                        let due = last.is_none_or(|t| t.elapsed().as_secs() >= u64::from(rss.refresh_minutes.max(5)) * 60);
                        if rss.enabled && !rss.feeds.is_empty() && due {
                            last = Some(std::time::Instant::now());
                            let qm2 = Arc::clone(&qm);
                            crate::services::spawn(async move { qm2.check_feeds().await });
                        }
                    }
                })
                .ok();
        }
        {
            // Remove old finished downloads from the list (Options › Files).
            let weak = Arc::downgrade(&qm);
            std::thread::Builder::new()
                .name("list-cleanup".into())
                .spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(20));
                    loop {
                        let Some(qm) = weak.upgrade() else { break };
                        qm.remove_old_finished();
                        drop(qm);
                        std::thread::sleep(std::time::Duration::from_secs(30 * 60));
                    }
                })
                .ok();
        }
        {
            // Queue: start waiting downloads when a slot is free (simultaneous-download limit).
            let weak = Arc::downgrade(&qm);
            std::thread::Builder::new()
                .name("download-queue".into())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    let Some(qm) = weak.upgrade() else { break };
                    qm.fill_free_slots();
                })
                .ok();
        }
        if TorrentServiceImpl::available() {
            // Fast-resume: save changed torrents every 30 s so a crash loses little.
            let weak = Arc::downgrade(&qm);
            std::thread::Builder::new()
                .name("torrent-resume".into())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(30));
                    let Some(qm) = weak.upgrade() else { break };
                    if !qm.torrents.read().is_empty() {
                        TorrentServiceImpl::save_resume(5_000);
                    }
                })
                .ok();
        }
        qm
    }

    pub fn subscribe(&self) -> broadcast::Receiver<DownloadSnapshot> {
        QueueServiceTrait::subscribe(self)
    }

    fn load_history(&self) {
        let items_res = {
            let mut conn_guard = match self.conn.lock() {
                Ok(guard) => guard,
                Err(_) => return,
            };
            DownloadItem::all(&mut conn_guard)
        };

        let mirror_map = self
            .conn
            .lock()
            .ok()
            .and_then(|mut c| crate::model::MirrorItem::all_by_download(&mut c).ok())
            .unwrap_or_default();
        let video_map = self
            .conn
            .lock()
            .ok()
            .and_then(|mut c| crate::model::VideoChoiceItem::all_by_download(&mut c).ok())
            .unwrap_or_default();
        let limit_map: HashMap<DownloadId, u64> = std::fs::read_to_string(limits_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        let request_map = self
            .conn
            .lock()
            .ok()
            .and_then(|mut c| crate::model::RequestHeaderItem::all_by_download(&mut c).ok())
            .unwrap_or_default();
        if let Ok(items) = items_res {
            info!("Loaded {} items from database history", items.len());
            let mut tasks = self.tasks.write();
            let settings = self.settings.read().clone();

            for mut item in items {
                if item.status != DownloadStatus::Completed && crate::services::r#impl::video_site_service_impl::is_error_as_name(&item.url, &item.filename) {
                    let dest = PathBuf::from(&item.destination).with_file_name(crate::services::VIDEO_PLACEHOLDER);
                    item.filename = crate::services::VIDEO_PLACEHOLDER.to_string();
                    item.destination = dest.to_string_lossy().into_owned();
                    if let Ok(mut c) = self.conn.lock() {
                        let _ = DownloadItem::update_destination(&mut c, item.download_id, &item.destination, &item.filename);
                    }
                }
                if item.mime_type.as_deref() == Some(TORRENT_MIME) {
                    self.restore_torrent(&item);
                    continue;
                }
                let dest = PathBuf::from(&item.destination);
                if matches!(item.status, DownloadStatus::Downloading | DownloadStatus::Queued) {
                    self.unfinished_at_start.write().push(item.download_id);
                }
                if let Ok(task) = DownloadServiceImpl::new(item.download_id, item.url, dest, settings.clone()) {
                    task.restore_state(item.status, item.downloaded_bytes.max(0) as u64, item.total_bytes.max(0) as u64);
                    if let Some(m) = mirror_map.get(&item.download_id) {
                        task.set_mirrors(m.clone());
                    }
                    if let Some(r) = request_map.get(&item.download_id) {
                        task.set_request_details(r.clone());
                    }
                    if let Some(choice) = video_map.get(&item.download_id) {
                        task.set_video_choice(*choice);
                    }
                    if let Some(kbps) = limit_map.get(&item.download_id) {
                        task.task_limit.set(kbps * 1024);
                    }
                    if let Ok(mut c) = self.conn.lock() {
                        if let Ok(rows) = SegmentItem::for_download(&mut c, item.download_id) {
                            if !rows.is_empty() {
                                task.restore_segments(rows.into_iter().map(segment_from_row).collect());
                            }
                        }
                    }
                    let task = Arc::new(task);
                    // Same listener as new downloads, so progress after a restart is saved.
                    self.attach_listener(&task, item.status == DownloadStatus::Completed);
                    tasks.insert(item.download_id, ManagedTask { task, handle: None });
                }
            }
        }
    }

    pub async fn add_download(
        self: &Arc<Self>,
        url: &str,
        destination: Option<PathBuf>,
        auto_start: bool,
    ) -> Result<DownloadId> {
        self.add_download_as(url, destination, None, auto_start).await
    }

    /// Same as [`add_download`](Self::add_download), with an optional "Save As" file name.
    /// A blank or path-like override falls back to the name derived from the URL.
    pub async fn add_download_as(
        self: &Arc<Self>,
        url: &str,
        destination: Option<PathBuf>,
        filename_override: Option<String>,
        auto_start: bool,
    ) -> Result<DownloadId> {
        self.add_download_with(url, destination, filename_override, auto_start, crate::services::RequestDetails::default()).await
    }

    /// Same as [`add_download_as`](Self::add_download_as), sending the browser's Referer and
    /// cookies with every request (and after restarts).
    pub async fn add_download_with(
        self: &Arc<Self>,
        url: &str,
        destination: Option<PathBuf>,
        filename_override: Option<String>,
        auto_start: bool,
        request: crate::services::RequestDetails,
    ) -> Result<DownloadId> {
        if TorrentServiceImpl::is_torrent_url(url) || is_local_torrent(url) {
            return self.add_torrent_download(url, destination, auto_start).await;
        }
        let settings = self.settings.read().clone();
        let filename = filename_override
            .map(|f| f.trim().to_string())
            .filter(|f| !f.is_empty() && !f.contains(['/', '\\', ':']) && f != "." && f != "..")
            .unwrap_or_else(|| {
                let name = crate::config::apply_replace_rules(&crate::services::NetworkServiceImpl::extract_filename_from_url(url), &settings.filename_rules);
                // A stream playlist becomes one video file.
                if crate::services::VideoSiteServiceTrait::is_video_page(&crate::services::VideoSiteServiceImpl, url) {
                    // The real name comes from the video's title once yt-dlp has it.
                    return "video.mp4".to_string();
                }
                let dash = crate::services::DashServiceTrait::is_dash_url(&crate::services::DashServiceImpl, url);
                if dash || crate::services::HlsServiceTrait::is_hls_url(&crate::services::HlsServiceImpl, url) {
                    let stem = name.rsplit_once('.').map(|(s, _)| s).unwrap_or(&name);
                    let stem = if stem.is_empty() || stem.eq_ignore_ascii_case("index") || stem.eq_ignore_ascii_case("playlist") || stem.eq_ignore_ascii_case("master") {
                        "video".to_string()
                    } else {
                        stem.to_string()
                    };
                    format!("{}.{}", if stem == "manifest" { "video" } else { &stem }, if dash { "mp4" } else { "ts" })
                } else {
                    name
                }
            });
        // Options › Save to: a folder per category, else the default folder.
        let dest_dir = destination.unwrap_or_else(|| {
            let cat = crate::utils::file_category::FileCategory::from_filename(&filename);
            settings
                .category_folders
                .get(cat.label())
                .filter(|f| !f.trim().is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(&settings.download_dir))
        });
        let dest_dir = PathBuf::from(expand_folder_macros(&dest_dir.to_string_lossy(), url, &filename));
        let filename = if settings.add_date_to_names { with_date(&filename) } else { filename };
        let full_path = self.free_path(dest_dir.join(&filename), settings.if_file_exists);
        let filename = full_path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(filename);

        let now = chrono::Utc::now().timestamp();
        let item = DownloadItem {
            download_id: 0,
            url: url.to_string(),
            destination: full_path.to_string_lossy().to_string(),
            filename: filename.clone(),
            total_bytes: 0,
            downloaded_bytes: 0,
            status: DownloadStatus::Queued,
            mime_type: None,
            checksum: None,
            created_at: now,
            updated_at: now,
        };

        let id = {
            let mut conn = self
                .conn
                .lock()
                .map_err(|_| DatabaseException::LockError("Poisoned DB mutex".into()))?;
            let id = item.insert(&mut conn)?;
            if !request.is_empty() {
                crate::model::RequestHeaderItem::save(&mut conn, id, &request)?;
            }
            id
        };

        let task = Arc::new(DownloadServiceImpl::new(
            id,
            url.to_string(),
            full_path,
            settings,
        )?);
        task.set_request_details(request);

        self.attach_listener(&task, false);

        task.mark_queued();
        if auto_start {
            self.ready.write().insert(id);
        }
        self.tasks.write().insert(id, ManagedTask { task, handle: None });
        if auto_start {
            self.fill_free_slots();
        }

        Ok(id)
    }

    /// Adds a video in its own format and quality, whatever Options say.
    pub async fn add_video(
        self: &Arc<Self>,
        url: &str,
        destination: Option<PathBuf>,
        filename: Option<String>,
        auto_start: bool,
        request: crate::services::RequestDetails,
        choice: crate::constants::VideoChoice,
    ) -> Result<DownloadId> {
        // Started only once it knows its choice.
        let id = self.add_download_with(url, destination, filename, false, request).await?;
        if let Some(m) = self.tasks.read().get(&id) {
            m.task.set_video_choice(choice);
        }
        if let Ok(mut conn) = self.conn.lock() {
            crate::model::VideoChoiceItem::save(&mut conn, id, choice)?;
        }
        if auto_start {
            QueueServiceTrait::resume_download(self, id);
        }
        Ok(id)
    }

    /// Adds a magnet link, an http(s) .torrent link (fetched first) or a local .torrent file.
    async fn add_torrent_download(
        self: &Arc<Self>,
        url: &str,
        destination: Option<PathBuf>,
        auto_start: bool,
    ) -> Result<DownloadId> {
        let settings = self.settings.read().clone();
        let dest_dir = destination.unwrap_or_else(|| PathBuf::from(&settings.download_dir));
        let url = url.trim();
        let source = if url.starts_with("magnet:") || is_local_torrent(url) {
            url.to_string()
        } else {
            TorrentServiceImpl::fetch_torrent_file(url).await?.to_string_lossy().into_owned()
        };
        let fallback_name = torrent_display_name(&source, url);

        let now = chrono::Utc::now().timestamp();
        let item = DownloadItem {
            download_id: 0,
            url: source.clone(),
            destination: dest_dir.to_string_lossy().to_string(),
            filename: fallback_name.clone(),
            total_bytes: 0,
            downloaded_bytes: 0,
            status: if auto_start { DownloadStatus::Downloading } else { DownloadStatus::Paused },
            mime_type: Some(TORRENT_MIME.to_string()),
            checksum: None,
            created_at: now,
            updated_at: now,
        };

        let lt_id = TorrentServiceImpl::add(&source, &dest_dir, auto_start)?;
        {
            let ts = self.torrent_settings.read();
            for tracker in ts.extra_tracker_list() {
                TorrentServiceImpl::add_tracker(lt_id, &tracker);
            }
            if ts.sequential_by_default {
                TorrentServiceImpl::set_sequential(lt_id, true);
            }
        }
        let id = {
            let mut conn = self
                .conn
                .lock()
                .map_err(|_| DatabaseException::LockError("Poisoned DB mutex".into()))?;
            match item.insert(&mut conn) {
                Ok(id) => id,
                Err(e) => {
                    TorrentServiceImpl::remove(lt_id, false);
                    return Err(e);
                }
            }
        };
        self.torrents.write().insert(
            id,
            TorrentEntry { lt_id, source, dest_dir, fallback_name, last_status: None, load_error: None, announce_finish: true },
        );
        info!("Torrent download #{} added (libtorrent #{})", id, lt_id);
        Ok(id)
    }

    /// Re-adds a saved torrent at startup; libtorrent re-checks any data already on disk.
    fn restore_torrent(&self, item: &DownloadItem) {
        let dest_dir = PathBuf::from(&item.destination);
        let start = item.status == DownloadStatus::Downloading;
        let (lt_id, load_error) = match TorrentServiceImpl::add(&item.url, &dest_dir, start) {
            Ok(id) => (id, None),
            Err(e) => (-1, Some(e.to_string())),
        };
        self.torrents.write().insert(
            item.download_id,
            TorrentEntry {
                lt_id,
                source: item.url.clone(),
                dest_dir,
                fallback_name: item.filename.clone(),
                last_status: Some(item.status),
                load_error,
                // Already finished before this run: don't run "on finish" again.
                announce_finish: item.status != DownloadStatus::Completed,
            },
        );
    }

    /// Current state of every torrent, in the same shape as HTTP downloads. Status
    /// changes are written back to the database so the list survives a restart.
    fn torrent_snapshots(&self) -> Vec<DownloadSnapshot> {
        let mut out = Vec::new();
        let mut changed: Vec<(DownloadId, u64, u64, DownloadStatus)> = Vec::new();
        {
            let mut torrents = self.torrents.write();
            for (id, t) in torrents.iter_mut() {
                let snap = if t.lt_id >= 0 { TorrentServiceImpl::snapshot(t.lt_id) } else { None };
                let (name, total, done, speed, peers, seeds, status) = match &snap {
                    Some(s) => (
                        if s.name.is_empty() { t.fallback_name.clone() } else { s.name.clone() },
                        s.total_bytes,
                        s.downloaded_bytes,
                        s.download_speed,
                        s.peers,
                        s.seeds,
                        match s.status {
                            TorrentStatus::Queued => DownloadStatus::Queued,
                            TorrentStatus::Downloading => DownloadStatus::Downloading,
                            TorrentStatus::Paused => DownloadStatus::Paused,
                            TorrentStatus::Completed | TorrentStatus::Seeding => DownloadStatus::Completed,
                            TorrentStatus::Error => DownloadStatus::Error,
                        },
                    ),
                    None => (t.fallback_name.clone(), 0, 0, 0.0, 0, 0, DownloadStatus::Error),
                };
                let error_message = if status == DownloadStatus::Error {
                    t.load_error.clone().or_else(|| TorrentServiceImpl::error(t.lt_id)).or(Some("libtorrent lost this torrent".into()))
                } else {
                    None
                };
                if status == DownloadStatus::Completed && t.lt_id >= 0 && snap.is_some() {
                    self.enforce_seeding_limits(t.lt_id, t.last_status != Some(DownloadStatus::Completed));
                    // Once per torrent that wasn't already finished when it was loaded.
                    if t.announce_finish {
                        t.announce_finish = false;
                        let a = self.settings.read().automation.clone();
                        let path = t.dest_dir.join(&name).to_string_lossy().into_owned();
                        run_on_finish(&a, &path, &name, &t.source);
                        crate::services::StatsServiceTrait::record_completed(crate::services::StatsServiceImpl::global());
                    }
                }
                if t.last_status != Some(status) {
                    t.last_status = Some(status);
                    changed.push((*id, done, total, status));
                }
                let mut s = DownloadSnapshot {
                    id: *id,
                    url: t.source.clone(),
                    destination: t.dest_dir.join(&name).to_string_lossy().to_string(),
                    filename: name,
                    total_bytes: total,
                    downloaded_bytes: done,
                    speed_bytes_per_sec: if status == DownloadStatus::Downloading { speed } else { 0.0 },
                    status,
                    segment_count: 1,
                    segments: Vec::new(),
                    is_torrent: true,
                    peers,
                    seeds,
                    error_message,
                    progress_percent: 0.0,
                    eta_seconds: None,
                };
                s.progress_percent = s.calculate_progress();
                s.eta_seconds = s.calculate_eta();
                out.push(s);
            }
        }
        if !changed.is_empty() {
            if let Ok(mut conn) = self.conn.lock() {
                for (id, done, total, status) in changed {
                    let _ = DownloadItem::update_progress(&mut conn, id, done, total, status);
                }
            }
        }
        out
    }

    fn torrent_id(&self, id: DownloadId) -> Option<i32> {
        self.torrents.read().get(&id).map(|t| t.lt_id)
    }

    /// Forwards a task's snapshots to the UI, saves progress to the database, and on
    /// completion moves the file (Options › Files) and runs the virus scan.
    /// `already_done`: the task was restored as Completed, so nothing runs again.
    fn attach_listener(&self, task: &Arc<DownloadServiceImpl>, already_done: bool) {
        let mut sub = task.subscribe();
        let event_tx = self.event_tx.clone();
        let conn = Arc::clone(&self.conn);
        let settings = Arc::clone(&self.settings);
        let stop_sign = Arc::clone(&self.stop_sign);
        let ready = Arc::clone(&self.ready);
        let me = self.me.get().cloned();
        let password_requests = Arc::clone(&self.password_requests);
        let task = Arc::clone(task);
        crate::services::spawn(async move {
            let mut last_saved = std::time::Instant::now();
            let mut finished = already_done;
            let mut saved_as = task.destination().to_string_lossy().into_owned();
            while let Ok(snap) = sub.recv().await {
                let mut snap = snap;
                if snap.status == DownloadStatus::Completed && !finished {
                    finished = true;
                    let (automation, av, extraction) = {
                        let s = settings.read();
                        (s.automation.clone(), s.antivirus.clone(), s.extraction.clone())
                    };
                    if move_finished(&task, &automation.move_finished_to).await.is_some() {
                        snap = task.get_snapshot();
                    }
                    // The name can also change while downloading (video titles, .ts to .mp4).
                    if let Ok(mut c) = conn.lock() {
                        let _ = DownloadItem::update_destination(&mut c, snap.id, &snap.destination, &snap.filename);
                    }
                    remove_preview_link(&task.destination());
                    if *stop_sign.read() == Some(snap.id) {
                        info!("Download #{}: stop sign reached; nothing new will start", snap.id);
                        ready.write().clear();
                    }
                    // Expected checksum (Add dialog): verify before anything else runs on the file.
                    let expected = conn
                        .lock()
                        .ok()
                        .and_then(|mut c| DownloadItem::find(&mut c, snap.id).ok().flatten())
                        .and_then(|i| i.checksum);
                    if let Some((algo, want)) = expected.as_deref().and_then(crate::utils::parse_checksum) {
                        let path = std::path::PathBuf::from(&snap.destination);
                        let got = tokio::task::spawn_blocking(move || crate::utils::file_checksum(&path, algo))
                            .await
                            .ok()
                            .and_then(|r| r.ok());
                        match got {
                            Some(h) if h == want => info!("Download #{}: {} checksum OK", snap.id, algo),
                            other => {
                                let msg = format!(
                                    "{} checksum doesn't match: expected {}, got {}",
                                    algo,
                                    want,
                                    other.unwrap_or_else(|| "(couldn't read the file)".into())
                                );
                                tracing::warn!("Download #{}: {}", snap.id, msg);
                                task.mark_error(msg);
                                continue; // the error snapshot follows
                            }
                        }
                    }
                    if av.enabled && !av.program.trim().is_empty() {
                        scan_file(&av, &snap.destination);
                    }
                    // Unpack archives (first part of multi-part ones, once all parts are there).
                    let path = std::path::PathBuf::from(&snap.destination);
                    if extraction.enabled && crate::services::ExtractServiceTrait::is_archive_start(&crate::services::ExtractServiceImpl, &path) {
                        let ex = extraction.clone();
                        let r = tokio::task::spawn_blocking(move || crate::services::ExtractServiceImpl.extract(&path, &ex)).await;
                        match r {
                            Ok(Ok(dir)) => info!("Download #{}: extracted into {}", snap.id, dir.display()),
                            Ok(Err(e)) => {
                                tracing::warn!("Download #{}: not extracted: {}", snap.id, e);
                                if e.contains("password") && settings.read().ask_archive_password {
                                    password_requests.write().push((snap.id, std::path::PathBuf::from(&snap.destination)));
                                }
                            }
                            Err(_) => {}
                        }
                    }
                    run_on_finish(&automation, &snap.destination, &snap.filename, &snap.url);
                    crate::services::StatsServiceTrait::record_completed(crate::services::StatsServiceImpl::global());
                }
                // Options › Advanced: a server that says "too many requests" gets a new IP.
                if snap.status == DownloadStatus::Error {
                    let busy = snap.error_message.as_deref().is_some_and(|m| m.contains("429") || m.contains("503") || m.to_lowercase().contains("too many"));
                    let (auto, cmd) = {
                        let s = settings.read();
                        (s.auto_reconnect, s.reconnect_command.trim().to_string())
                    };
                    let now = chrono::Utc::now().timestamp();
                    let last = LAST_AUTO_RECONNECT.load(std::sync::atomic::Ordering::Relaxed);
                    if busy && auto && !cmd.is_empty() && now - last > 300 {
                        LAST_AUTO_RECONNECT.store(now, std::sync::atomic::Ordering::Relaxed);
                        let (task2, me2, id) = (Arc::clone(&task), me.clone(), snap.id);
                        crate::services::spawn(async move {
                            info!("Download #{}: server busy; reconnecting", id);
                            let ok = tokio::task::spawn_blocking(move || run_reconnect_command(&cmd)).await.unwrap_or(false);
                            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                            if ok {
                                if let Some(qm) = me2.and_then(|w| w.upgrade()) {
                                    task2.mark_queued();
                                    qm.ready.write().insert(id);
                                    qm.fill_free_slots();
                                }
                            }
                        });
                    }
                }
                // A video gets its title before it starts; Resume after a restart needs it.
                if !finished && snap.destination != saved_as {
                    saved_as = snap.destination.clone();
                    if let Ok(mut c) = conn.lock() {
                        let _ = DownloadItem::update_destination(&mut c, snap.id, &snap.destination, &snap.filename);
                    }
                }
                let _ = event_tx.send(snap.clone());
                let is_terminal = matches!(snap.status, DownloadStatus::Completed | DownloadStatus::Error | DownloadStatus::Paused);
                if is_terminal || last_saved.elapsed().as_millis() >= 500 {
                    last_saved = std::time::Instant::now();
                    if let Ok(mut c) = conn.lock() {
                        let _ = DownloadItem::update_progress(&mut c, snap.id, snap.downloaded_bytes, snap.total_bytes, snap.status);
                        persist_segments(&mut c, snap.id, snap.status, &snap.segments);
                    }
                }
            }
        });
    }

    /// Adds every new .torrent file in the watched folder. Each is copied into the app's
    /// torrents folder first (so the download survives a restart), then the original is
    /// renamed to .torrent.added so it isn't added twice.
    fn scan_watch_folder(self: &Arc<Self>) {
        let dir = self.torrent_settings.read().watch_folder.trim().to_string();
        if dir.is_empty() {
            return;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else { return };
        let store = crate::config::Config::app_data_dir().join("torrents").join("watched");
        for e in entries.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).map(|x| x.to_ascii_lowercase()).unwrap_or_default();
            if p.is_file() && ext == "crawljob" {
                // Link list (.crawljob): add every link it names, then mark it done.
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                let links = crate::services::LinkGrabberServiceTrait::parse_container(&crate::services::LinkGrabberServiceImpl, &text);
                let mut done = p.clone().into_os_string();
                done.push(".added");
                let _ = std::fs::rename(&p, &done);
                info!("Watched folder: {} link(s) from {}", links.len(), p.display());
                let qm = Arc::clone(self);
                crate::services::spawn(async move {
                    for link in links {
                        if let Err(e) = qm.add_download(&link, None, true).await {
                            tracing::warn!("Watched folder: couldn't add {}: {}", link, e);
                        }
                    }
                });
                continue;
            }
            if !p.is_file() || ext != "torrent" {
                continue;
            }
            let _ = std::fs::create_dir_all(&store);
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let copy = store.join(format!("{}-{}", chrono::Utc::now().timestamp_millis(), name));
            if std::fs::copy(&p, &copy).is_err() {
                continue;
            }
            let mut done = p.clone().into_os_string();
            done.push(".added");
            let _ = std::fs::rename(&p, &done);
            info!("Watched folder: adding {}", name);
            let qm = Arc::clone(self);
            let src = copy.to_string_lossy().into_owned();
            crate::services::spawn(async move {
                if let Err(e) = qm.add_download(&src, None, true).await {
                    tracing::warn!("Watched folder: couldn't add {}: {}", src, e);
                }
            });
        }
    }

    /// Checks every RSS feed once and adds new items that pass its rule. A feed with no
    /// rule only records its current items on the first check (so adding a feed doesn't
    /// download its whole history); after that, new items are added.
    pub async fn check_feeds(self: &Arc<Self>) {
        use crate::services::{RssRule, RssServiceImpl, RssServiceTrait};
        let path = crate::config::Config::app_data_dir().join("rss_seen.json");
        let mut seen: std::collections::HashMap<String, Vec<String>> = std::fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        let settings = self.settings.read().clone();
        let Ok(client) = NetworkServiceImpl::with_settings(&settings) else { return };
        for feed in settings.rss.feeds.iter().filter(|f| !f.url.trim().is_empty()) {
            let xml = match client.fetch_text(feed.url.trim()).await {
                Ok(x) => x,
                Err(e) => {
                    tracing::warn!("RSS: couldn't read {}: {}", feed.url, e);
                    continue;
                }
            };
            let items = RssServiceImpl.parse(&xml);
            let rule = RssRule { must_contain: feed.must_contain.clone(), must_not_contain: feed.must_not_contain.clone() };
            let first_check = !seen.contains_key(&feed.url);
            let known = seen.entry(feed.url.clone()).or_default();
            for item in items {
                if known.contains(&item.id) {
                    continue;
                }
                known.push(item.id.clone());
                let skip_history = first_check && rule.must_contain.trim().is_empty();
                if !skip_history && RssServiceImpl.matches(&rule, &item) {
                    info!("RSS: adding \"{}\" from {}", item.title, feed.url);
                    if let Err(e) = self.add_download(&item.url, None, true).await {
                        tracing::warn!("RSS: couldn't add {}: {}", item.url, e);
                    }
                }
            }
            // Keep the most recent ids only.
            if known.len() > 2000 {
                let cut = known.len() - 2000;
                known.drain(..cut);
            }
        }
        if let Ok(json) = serde_json::to_string(&seen) {
            let _ = std::fs::write(&path, json);
        }
    }

    pub fn category_of(&self, id: DownloadId) -> Option<String> {
        self.categories.read().get(&id).cloned()
    }

    /// Puts a download in a torrent category; with `move_files`, a torrent's data moves to
    /// the category's save folder (when it has one).
    pub fn set_category(&self, id: DownloadId, name: Option<&str>, move_files: bool) {
        if let Ok(mut c) = self.conn.lock() {
            if let Err(e) = crate::model::CategoryItem::set(&mut c, id, name) {
                tracing::warn!("Download #{}: {}", id, e);
                return;
            }
        }
        match name {
            Some(n) => {
                self.categories.write().insert(id, n.to_string());
                let folder = self.torrent_settings().categories.into_iter().find(|c| c.name == n).map(|c| c.save_path);
                if let Some(dir) = folder.filter(|f| !f.trim().is_empty()) {
                    if move_files && self.torrents.read().contains_key(&id) {
                        let dir = std::path::PathBuf::from(dir.trim());
                        let _ = std::fs::create_dir_all(&dir);
                        self.move_torrent(id, &dir);
                    }
                }
            }
            None => {
                self.categories.write().remove(&id);
            }
        }
    }

    /// Deletes a category: removed from the settings and from every download.
    pub fn remove_category(&self, name: &str) {
        let mut s = self.torrent_settings();
        s.categories.retain(|c| c.name != name);
        let _ = self.update_torrent_settings(s);
        if let Ok(mut c) = self.conn.lock() {
            let _ = crate::model::CategoryItem::rename(&mut c, name, None);
        }
        self.categories.write().retain(|_, v| v != name);
    }

    /// Stop after this download: when it finishes, nothing new starts (None clears it).
    pub fn set_stop_sign(&self, id: Option<DownloadId>) {
        *self.stop_sign.write() = id;
    }

    pub fn stop_sign(&self) -> Option<DownloadId> {
        *self.stop_sign.read()
    }

    /// Skips a download (paused, and left alone by Resume all) or takes it back.
    pub fn set_skipped(&self, id: DownloadId, skip: bool) {
        if skip {
            self.skipped.write().insert(id);
            QueueServiceTrait::pause_download(self, id);
        } else {
            self.skipped.write().remove(&id);
        }
    }

    pub fn is_skipped(&self, id: DownloadId) -> bool {
        self.skipped.read().contains(&id)
    }

    /// Starts a download now, ignoring the simultaneous-download and per-server limits.
    pub fn force_start(self: &Arc<Self>, id: DownloadId) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::force_start(lt);
            return;
        }
        self.skipped.write().remove(&id);
        let ok = self.tasks.read().get(&id).is_some_and(|m| !matches!(m.task.status(), DownloadStatus::Downloading | DownloadStatus::Completed));
        if ok {
            self.start_task(id);
        }
    }

    /// Renames a download's file (on disk too when it is finished). Not while it runs.
    pub fn rename(&self, id: DownloadId, new_name: &str) -> std::result::Result<(), String> {
        let name = new_name.trim();
        if name.is_empty() || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
            return Err("that isn't a valid file name".into());
        }
        let task = self.tasks.read().get(&id).map(|m| Arc::clone(&m.task)).ok_or("only files can be renamed here")?;
        if task.status() == DownloadStatus::Downloading {
            return Err("pause it first".into());
        }
        let old = task.destination();
        let new = old.with_file_name(name);
        if new.exists() {
            return Err("a file with that name already exists".into());
        }
        if old.is_file() {
            std::fs::rename(&old, &new).map_err(|e| e.to_string())?;
        }
        if let Some(partial) = crate::utils::existing_temp_sidecar(&old) {
            let _ = std::fs::rename(&partial, crate::utils::temp_sidecar(&new));
        }
        task.set_destination(new.clone());
        if let Ok(mut c) = self.conn.lock() {
            let _ = DownloadItem::update_destination(&mut c, id, &new.to_string_lossy(), name);
        }
        Ok(())
    }

    /// Queue position: lower starts first (Move up / down). Defaults to the download's id.
    pub fn order_key(&self, id: DownloadId) -> i64 {
        self.order.read().get(&id).copied().unwrap_or(id)
    }

    /// Moves the selected downloads up, down, to the top or to the bottom of the queue.
    pub fn move_downloads(&self, ids: &[DownloadId], to: crate::constants::MoveTo) {
        use crate::constants::MoveTo;
        let mut all: Vec<DownloadId> = self.tasks.read().keys().copied().chain(self.torrents.read().keys().copied()).collect();
        all.sort_by_key(|id| self.order_key(*id));
        let picked: std::collections::HashSet<DownloadId> = ids.iter().copied().collect();
        match to {
            MoveTo::Top | MoveTo::Bottom => {
                let (mut sel, rest): (Vec<_>, Vec<_>) = all.into_iter().partition(|id| picked.contains(id));
                all = if to == MoveTo::Top { sel.extend(rest); sel } else { let mut r = rest; r.extend(sel); r };
            }
            MoveTo::Up => {
                for i in 1..all.len() {
                    if picked.contains(&all[i]) && !picked.contains(&all[i - 1]) {
                        all.swap(i, i - 1);
                    }
                }
            }
            MoveTo::Down => {
                for i in (0..all.len().saturating_sub(1)).rev() {
                    if picked.contains(&all[i]) && !picked.contains(&all[i + 1]) {
                        all.swap(i, i + 1);
                    }
                }
            }
        }
        let map: HashMap<DownloadId, i64> = all.iter().enumerate().map(|(i, id)| (*id, i as i64)).collect();
        if let Ok(json) = serde_json::to_string(&map) {
            let _ = std::fs::write(order_path(), json);
        }
        *self.order.write() = map;
    }

    pub fn comment(&self, id: DownloadId) -> Option<String> {
        self.comments.read().get(&id).cloned()
    }

    pub fn set_comment(&self, id: DownloadId, text: &str) {
        if let Ok(mut c) = self.conn.lock() {
            let _ = crate::model::CommentItem::save(&mut c, id, text);
        }
        let mut m = self.comments.write();
        if text.trim().is_empty() {
            m.remove(&id);
        } else {
            m.insert(id, text.trim().to_string());
        }
    }

    /// This download's own speed limit in KB/s (0 = only the global limit).
    pub fn speed_limit(&self, id: DownloadId) -> u64 {
        self.tasks.read().get(&id).map(|m| m.task.task_limit.get() / 1024).unwrap_or(0)
    }

    pub fn set_speed_limit(&self, id: DownloadId, kbps: u64) {
        if let Some(m) = self.tasks.read().get(&id) {
            m.task.task_limit.set(kbps * 1024);
        }
        let mut map: HashMap<DownloadId, u64> = std::fs::read_to_string(limits_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
        if kbps == 0 {
            map.remove(&id);
        } else {
            map.insert(id, kbps);
        }
        if let Ok(json) = serde_json::to_string(&map) {
            let _ = std::fs::write(limits_path(), json);
        }
    }

    /// Next archive that needs a password from the user.
    pub fn take_password_request(&self) -> Option<(DownloadId, PathBuf)> {
        let mut v = self.password_requests.write();
        (!v.is_empty()).then(|| v.remove(0))
    }

    /// Compares a finished file with what the server has now (size and date).
    pub async fn check_newer(&self, id: DownloadId) -> std::result::Result<String, String> {
        let task = self.tasks.read().get(&id).map(|m| Arc::clone(&m.task)).ok_or("only files can be checked")?;
        let caps = task.client.probe(&task.url).await.map_err(|e| e.to_string())?;
        let meta = std::fs::metadata(task.destination()).map_err(|_| "the file isn't there any more".to_string())?;
        let size_changed = caps.content_length.is_some_and(|n| n != meta.len());
        let newer = caps
            .last_modified
            .as_deref()
            .and_then(|d| chrono::DateTime::parse_from_rfc2822(d).ok())
            .zip(meta.modified().ok())
            .is_some_and(|(server, local)| server.timestamp() > chrono::DateTime::<chrono::Utc>::from(local).timestamp() + 60);
        Ok(if size_changed || newer {
            "The server has a different version; Reset (start over) downloads it again".into()
        } else {
            "The file is the same as on the server".into()
        })
    }

    /// Starts a stopped download over: deletes its file and partial data.
    pub fn reset(&self, id: DownloadId) -> std::result::Result<(), String> {
        let task = self.tasks.read().get(&id).map(|m| Arc::clone(&m.task)).ok_or("only files can be reset")?;
        if task.status() == DownloadStatus::Downloading {
            return Err("pause it first".into());
        }
        let dest = task.destination();
        let _ = std::fs::remove_file(&dest);
        for sidecar in crate::utils::all_temp_sidecars(&dest) {
            let _ = std::fs::remove_file(sidecar);
        }
        task.restore_state(DownloadStatus::Queued, 0, 0);
        if let Ok(mut c) = self.conn.lock() {
            let _ = SegmentItem::save_all(&mut c, id, &[]);
            let _ = DownloadItem::update_progress(&mut c, id, 0, 0, DownloadStatus::Queued);
        }
        Ok(())
    }

    /// Takes finished downloads whose files were deleted or moved away off the list.
    pub fn remove_missing_files(&self) -> usize {
        let gone: Vec<DownloadId> = self
            .tasks
            .read()
            .iter()
            .filter(|(_, m)| m.task.status() == DownloadStatus::Completed && !m.task.destination().exists())
            .map(|(id, _)| *id)
            .collect();
        for id in &gone {
            self.delete_download(*id, false);
        }
        gone.len()
    }

    /// Copies the download list database into backups\ (keeps the 5 newest).
    pub fn backup_list(&self) -> std::result::Result<std::path::PathBuf, String> {
        use diesel::RunQueryDsl;
        let dir = crate::config::Config::app_data_dir().join("backups");
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let file = dir.join(format!("downloads-{}.db", chrono::Local::now().format("%Y%m%d-%H%M%S")));
        let path = file.to_string_lossy().replace('\'', "''");
        {
            let mut c = self.conn.lock().map_err(|_| "database busy".to_string())?;
            diesel::sql_query(format!("VACUUM INTO '{}'", path)).execute(&mut *c).map_err(|e| e.to_string())?;
        }
        let mut old: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("downloads-")))
            .collect();
        old.sort();
        while old.len() > 5 {
            let _ = std::fs::remove_file(old.remove(0));
        }
        Ok(file)
    }

    /// Points a stopped download at a new address (e.g. a refreshed link); the part already
    /// downloaded is kept and continued.
    pub fn change_url(&self, id: DownloadId, url: &str) -> std::result::Result<(), String> {
        let url = url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err("the address must start with http:// or https://".into());
        }
        let mut tasks = self.tasks.write();
        let m = tasks.get_mut(&id).ok_or("only files can be changed here")?;
        if m.task.status() == DownloadStatus::Downloading {
            return Err("pause it first".into());
        }
        let old = Arc::clone(&m.task);
        let settings = self.settings.read().clone();
        let task = DownloadServiceImpl::new(id, url.to_string(), old.destination(), settings).map_err(|e| e.to_string())?;
        let snap = old.get_snapshot();
        task.restore_state(snap.status, snap.downloaded_bytes, snap.total_bytes);
        task.set_mirrors(old.mirrors());
        task.set_request_details(old.request_details());
        let task = Arc::new(task);
        m.task = Arc::clone(&task);
        m.handle = None;
        drop(tasks);
        self.attach_listener(&task, snap.status == DownloadStatus::Completed);
        if let Ok(mut c) = self.conn.lock() {
            let _ = DownloadItem::update_url(&mut c, id, url);
        }
        Ok(())
    }

    /// Tags of one download (empty when it has none).
    pub fn tags_of(&self, id: DownloadId) -> Vec<String> {
        self.tags.read().get(&id).cloned().unwrap_or_default()
    }

    /// Every tag in use with how many downloads carry it, sorted by name.
    pub fn tag_counts(&self) -> Vec<(String, usize)> {
        let mut counts: Vec<(String, usize)> = Vec::new();
        for list in self.tags.read().values() {
            for t in list {
                match counts.iter_mut().find(|(n, _)| n == t) {
                    Some((_, c)) => *c += 1,
                    None => counts.push((t.clone(), 1)),
                }
            }
        }
        counts.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        counts
    }

    pub fn has_tag(&self, id: DownloadId, tag: &str) -> bool {
        self.tags.read().get(&id).is_some_and(|l| l.iter().any(|t| t == tag))
    }

    /// Replaces the tags of a download.
    pub fn set_tags(&self, id: DownloadId, new_tags: Vec<String>) {
        if let Ok(mut c) = self.conn.lock() {
            if let Err(e) = TagItem::replace_for_download(&mut c, id, &new_tags) {
                tracing::warn!("Download #{}: {}", id, e);
                return;
            }
        }
        let mut map = self.tags.write();
        if new_tags.is_empty() {
            map.remove(&id);
        } else {
            map.insert(id, new_tags);
        }
    }

    /// Saves other addresses for the same file and gives them to the running task.
    pub fn set_mirrors(&self, id: DownloadId, urls: Vec<String>) {
        if let Ok(mut c) = self.conn.lock() {
            if let Err(e) = crate::model::MirrorItem::replace_for_download(&mut c, id, &urls) {
                tracing::warn!("Download #{}: {}", id, e);
            }
        }
        if let Some(m) = self.tasks.read().get(&id) {
            m.task.set_mirrors(urls);
        }
    }

    /// A file the default player can open while the download runs: the finished file, or a
    /// hard link "Preview - <name>" to the partly written one (no copy is made).
    pub fn preview_path(&self, id: DownloadId) -> std::result::Result<PathBuf, String> {
        if self.torrents.read().contains_key(&id) {
            return Err("For torrents, turn on \"Download in order\" and open the file from its folder.".into());
        }
        let tasks = self.tasks.read();
        let m = tasks.get(&id).ok_or("This download is no longer in the list")?;
        let dest = m.task.destination();
        if m.task.status() == DownloadStatus::Completed && dest.is_file() {
            return Ok(dest);
        }
        let partial = crate::utils::existing_temp_sidecar(&dest)
            .into_iter()
            .chain(std::iter::once(dest.with_extension("video.part")))
            .find(|p| p.is_file())
            .ok_or("Nothing has been written yet. Start the download first.")?;
        let link = preview_link(&dest);
        let _ = std::fs::remove_file(&link);
        std::fs::hard_link(&partial, &link).map_err(|e| format!("Couldn't make a preview file: {}", e))?;
        Ok(link)
    }

    /// Remembers the checksum to verify when this download finishes.
    pub fn set_expected_checksum(&self, id: DownloadId, checksum: &str) {
        if let Ok(mut c) = self.conn.lock() {
            let _ = DownloadItem::update_checksum(&mut c, id, checksum.trim());
        }
    }

    /// Removes finished downloads older than Options › Files › "remove after N days"
    /// from the list. Files on disk are kept.
    pub fn remove_old_finished(&self) {
        let days = self.settings.read().automation.remove_finished_after_days;
        if days == 0 {
            return;
        }
        let cutoff = chrono::Utc::now().timestamp() - i64::from(days) * 86_400;
        let old: Vec<DownloadId> = match self.conn.lock() {
            Ok(mut c) => DownloadItem::all(&mut c)
                .unwrap_or_default()
                .into_iter()
                .filter(|i| i.status == DownloadStatus::Completed && i.updated_at > 0 && i.updated_at < cutoff)
                .map(|i| i.download_id)
                .collect(),
            Err(_) => return,
        };
        for id in old {
            info!("Removing download #{} from the list (finished more than {} days ago)", id, days);
            QueueServiceTrait::delete_download(self, id, false);
        }
    }

    /// Number of HTTP downloads currently transferring.
    fn active_count(&self) -> usize {
        self.tasks.read().values().filter(|m| m.task.status() == DownloadStatus::Downloading).count()
    }

    /// Starts queued downloads (highest priority first, then oldest) while slots are free.
    /// True while the download quota (Options › Connection) is used up.
    pub fn quota_exceeded(&self) -> bool {
        let q = self.settings.read().quota.clone();
        q.enabled
            && q.megabytes > 0
            && RateLimiterServiceImpl::global().bytes_within(std::time::Duration::from_secs(u64::from(q.hours.max(1)) * 3600))
                >= q.megabytes * 1024 * 1024
    }

    pub fn fill_free_slots(self: &Arc<Self>) {
        if self.quota_exceeded() {
            return; // wait until the quota window frees up
        }
        if self.stop_sign.read().is_some_and(|id| self.tasks.read().get(&id).is_none_or(|m| m.task.status() == DownloadStatus::Completed)) {
            return; // the stop sign was reached: nothing new starts until it is cleared
        }
        let min_battery = self.settings.read().min_battery_percent;
        if min_battery > 0 {
            if let Some((pct, on_battery)) = PlatformServiceImpl.battery() {
                if on_battery && (pct as u32) < min_battery {
                    return; // Options › Advanced: battery too low to start more
                }
            }
        }
        let mut limit = self.settings.read().max_concurrent_downloads.max(1) as usize;
        // Options › Advanced: start a few more while everything together is slow.
        let (below, extra) = {
            let s = self.settings.read();
            (s.extra_when_below_kbps as f64 * 1024.0, s.extra_downloads as usize)
        };
        if below > 0.0 && extra > 0 && self.active_count() >= limit {
            let total: f64 = self
                .tasks
                .read()
                .values()
                .filter(|m| m.task.status() == DownloadStatus::Downloading)
                .map(|m| m.task.get_snapshot().speed_bytes_per_sec)
                .sum();
            if total < below {
                limit += extra;
            }
        }
        let mut free = limit.saturating_sub(self.active_count());
        if free == 0 {
            return;
        }
        let mut queued: Vec<(Priority, DownloadId)> = {
            let pr = self.priorities.read();
            let ready = self.ready.read();
            self.tasks
                .read()
                .iter()
                .filter(|(id, m)| m.task.status() == DownloadStatus::Queued && ready.contains(id))
                .map(|(id, _)| (pr.get(id).copied().unwrap_or_default(), *id))
                .collect()
        };
        {
            let order = self.order.read();
            let key = |id: &DownloadId| order.get(id).copied().unwrap_or(*id);
            queued.sort_by(|a, b| b.0.cmp(&a.0).then(key(&a.1).cmp(&key(&b.1))));
        }
        // Options › Advanced: at most N downloads from one server at once.
        let per_host = self.settings.read().max_downloads_per_host as usize;
        let host_of = |id: &DownloadId| {
            self.tasks.read().get(id).and_then(|m| url::Url::parse(&m.task.url).ok()).and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
        };
        let mut running_per_host: HashMap<String, usize> = HashMap::new();
        if per_host > 0 {
            let running: Vec<DownloadId> =
                self.tasks.read().iter().filter(|(_, m)| m.task.status() == DownloadStatus::Downloading).map(|(id, _)| *id).collect();
            for id in running {
                *running_per_host.entry(host_of(&id)).or_insert(0) += 1;
            }
        }
        for (_, id) in queued {
            if free == 0 {
                break;
            }
            if per_host > 0 {
                let host = host_of(&id);
                let n = running_per_host.entry(host).or_insert(0);
                if *n >= per_host {
                    continue;
                }
                *n += 1;
            }
            self.start_task(id);
            free -= 1;
        }
    }

    /// Runs one HTTP download now (no-op if it's already running).
    fn start_task(self: &Arc<Self>, id: DownloadId) {
        self.ready.write().remove(&id);
        // The last run may still be stopping (pause, then resume right away).
        let (task, previous) = {
            let mut tasks = self.tasks.write();
            let Some(m) = tasks.get_mut(&id) else { return };
            (Arc::clone(&m.task), m.handle.take().filter(|h| !h.is_finished()))
        };
        task.resume();
        if previous.is_some() {
            task.request_stop();
        }
        if let Ok(mut conn) = self.conn.lock() {
            let _ = DownloadItem::update_status(&mut conn, id, DownloadStatus::Downloading);
        }
        let task_clone = Arc::clone(&task);
        let handle = crate::services::spawn(async move {
            if let Some(previous) = previous {
                let _ = previous.await;
                if task_clone.status() != DownloadStatus::Downloading {
                    return; // paused or removed again while waiting
                }
            }
            let _ = task_clone.run().await;
        });
        if let Some(m) = self.tasks.write().get_mut(&id) {
            m.handle = Some(handle);
        }
    }

    /// One scheduler check (every 15 s). `last_fired` stops a start/stop running twice
    /// in the same minute; `armed` is set by a scheduled start and cleared by the
    /// "when done" action.
    fn scheduler_tick(self: &Arc<Self>, last_fired: &mut String, armed: &mut bool) {
        use chrono::{Datelike, Timelike};
        // The speed window (Options › Scheduler) can change the limit at any minute.
        RateLimiterServiceImpl::global().set_limit(self.settings.read().effective_limit_bytes());
        let sch = self.settings.read().scheduler.clone();
        if !sch.enabled {
            *armed = false;
            return;
        }
        let now = chrono::Local::now();
        let today = sch.days[now.weekday().num_days_from_monday() as usize];
        let minute = now.format("%Y-%m-%d %H:%M").to_string();
        let hm = (now.hour(), now.minute());
        if today && *last_fired != minute {
            if crate::config::parse_hhmm(&sch.start_at) == Some(hm) {
                *last_fired = minute.clone();
                info!("Scheduler: starting downloads");
                self.resume_all();
                *armed = true;
                return;
            }
            if crate::config::parse_hhmm(&sch.stop_at) == Some(hm) {
                *last_fired = minute;
                info!("Scheduler: stopping downloads");
                self.pause_all();
                return;
            }
        }
        if *armed && sch.when_done != crate::constants::WhenDone::Nothing {
            let busy = self.get_all_snapshots().iter().any(|s| {
                matches!(s.status, DownloadStatus::Downloading | DownloadStatus::Queued)
            });
            if !busy {
                *armed = false;
                info!("Scheduler: all downloads finished, {:?}", sch.when_done);
                match sch.when_done {
                    crate::constants::WhenDone::ExitApp => {
                        TorrentServiceImpl::save_resume(5_000);
                        std::process::exit(0);
                    }
                    crate::constants::WhenDone::Sleep => PlatformServiceImpl.power_action(false),
                    crate::constants::WhenDone::ShutDown => {
                        TorrentServiceImpl::save_resume(5_000);
                        PlatformServiceImpl.power_action(true)
                    }
                    crate::constants::WhenDone::Nothing => {}
                }
            }
        }
    }

    /// "name.ext" -> "name (1).ext" until the path is free (when renaming is chosen).
    fn free_path(&self, path: PathBuf, rule: FileExistsAction) -> PathBuf {
        if rule == FileExistsAction::Overwrite {
            return path;
        }
        let taken = |p: &PathBuf| {
            p.exists() || self.tasks.read().values().any(|m| m.task.destination() == *p)
        };
        if !taken(&path) {
            return path;
        }
        let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let dir = path.parent().map(PathBuf::from).unwrap_or_default();
        (1..10_000)
            .map(|n| dir.join(format!("{} ({}){}", stem, n, ext)))
            .find(|p| !taken(p))
            .unwrap_or(path)
    }

    pub fn priority(&self, id: DownloadId) -> Priority {
        self.priorities.read().get(&id).copied().unwrap_or_default()
    }

    pub fn set_priority(&self, id: DownloadId, priority: Priority) {
        {
            let mut p = self.priorities.write();
            if priority == Priority::Normal {
                p.remove(&id);
            } else {
                p.insert(id, priority);
            }
        }
        if let Ok(json) = serde_json::to_string(&*self.priorities.read()) {
            let _ = std::fs::write(priorities_path(), json);
        }
    }

    /// Stops seeding when the user's limits are reached (or right away if seeding is off).
    fn enforce_seeding_limits(&self, lt_id: i32, just_finished: bool) {
        let ts = self.torrent_settings.read().clone();
        if !ts.seed_finished {
            if just_finished {
                TorrentServiceImpl::pause(lt_id);
            }
            return;
        }
        if ts.seed_ratio_limit <= 0.0 && ts.seed_time_limit_minutes == 0 {
            return;
        }
        if let Some(d) = TorrentServiceImpl::details(lt_id) {
            let ratio_hit = ts.seed_ratio_limit > 0.0 && d.ratio() >= ts.seed_ratio_limit;
            let time_hit = ts.seed_time_limit_minutes > 0
                && d.extra.seeding_seconds >= i64::from(ts.seed_time_limit_minutes) * 60;
            if ratio_hit || time_hit {
                TorrentServiceImpl::pause(lt_id);
            }
        }
    }

    /// libtorrent id for one of our torrent downloads.
    fn live_torrent(&self, id: DownloadId) -> Option<i32> {
        self.torrent_id(id).filter(|lt| *lt >= 0)
    }

    pub fn is_torrent(&self, id: DownloadId) -> bool {
        self.torrents.read().contains_key(&id)
    }

    /// Files, trackers, peers, pieces and totals for the details window.
    pub fn torrent_details(&self, id: DownloadId) -> Option<TorrentDetails> {
        self.live_torrent(id).and_then(TorrentServiceImpl::details)
    }

    pub fn set_torrent_file_priority(&self, id: DownloadId, file_index: i32, priority: i32) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::set_file_priority(lt, file_index, priority);
        }
    }

    pub fn set_torrent_sequential(&self, id: DownloadId, on: bool) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::set_sequential(lt, on);
        }
    }

    pub fn set_torrent_limits(&self, id: DownloadId, download_kbps: u32, upload_kbps: u32) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::set_limits(lt, download_kbps, upload_kbps);
        }
    }

    pub fn torrent_force_start(&self, id: DownloadId) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::force_start(lt);
        }
    }

    pub fn set_torrent_super_seeding(&self, id: DownloadId, on: bool) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::set_super_seeding(lt, on);
        }
    }

    pub fn set_torrent_first_last(&self, id: DownloadId, on: bool) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::set_first_last(lt, on);
        }
    }

/// HTTP sources of a download: a torrent's web seeds, or a file's address and mirrors.
    pub fn http_sources(&self, id: DownloadId) -> Vec<String> {
        if let Some(lt) = self.live_torrent(id) {
            return TorrentServiceImpl::web_seeds(lt);
        }
        match self.tasks.read().get(&id) {
            Some(m) => std::iter::once(m.task.url.clone()).chain(m.task.mirrors()).collect(),
            None => Vec::new(),
        }
    }

    pub fn torrent_connect_peer(&self, id: DownloadId, ip: &str, port: u16) -> bool {
        self.live_torrent(id).is_some_and(|lt| TorrentServiceImpl::connect_peer(lt, ip, port))
    }

    /// Moves a torrent's files to `dir` and records the new folder.
    pub fn move_torrent(&self, id: DownloadId, dir: &std::path::Path) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::move_storage(lt, dir);
            let name = match self.torrents.write().get_mut(&id) {
                Some(t) => {
                    t.dest_dir = dir.to_path_buf();
                    t.fallback_name.clone()
                }
                None => String::new(),
            };
            if let Ok(mut c) = self.conn.lock() {
                let _ = DownloadItem::update_destination(&mut c, id, &dir.join(&name).to_string_lossy(), &name);
            }
        }
    }

    pub fn add_torrent_tracker(&self, id: DownloadId, url: &str) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::add_tracker(lt, url);
        }
    }

    pub fn force_torrent_recheck(&self, id: DownloadId) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::force_recheck(lt);
        }
    }

    pub fn force_torrent_reannounce(&self, id: DownloadId) {
        if let Some(lt) = self.live_torrent(id) {
            TorrentServiceImpl::force_reannounce(lt);
        }
    }

    pub fn torrent_settings(&self) -> TorrentSettings {
        self.torrent_settings.read().clone()
    }

    /// Bans a peer address (the port, if any, is dropped) and saves it. False if invalid.
    pub fn ban_peer(&self, address: &str) -> bool {
        let Some(ip) = peer_ip(address) else { return false };
        let mut s = self.torrent_settings();
        if !s.banned_peers.contains(&ip) {
            s.banned_peers.push(ip);
        }
        self.update_torrent_settings(s).is_ok()
    }

    pub fn unban_peer(&self, ip: &str) {
        let mut s = self.torrent_settings();
        s.banned_peers.retain(|b| b != ip);
        let _ = self.update_torrent_settings(s);
    }

    /// Saves and applies new torrent options to the running session.
    pub fn update_torrent_settings(&self, settings: TorrentSettings) -> std::result::Result<(), String> {
        settings.save()?;
        TorrentServiceImpl::apply_settings(&settings);
        *self.torrent_settings.write() = settings;
        Ok(())
    }

    /// Writes fast-resume data now (used before the app exits).
    pub fn save_torrent_state(&self) {
        if TorrentServiceImpl::available() && !self.torrents.read().is_empty() {
            let n = TorrentServiceImpl::save_resume(5_000);
            info!("Saved fast-resume data for {} torrent(s)", n);
        }
    }

    /// Applies new settings to downloads added from now on (running tasks keep theirs).
    pub fn update_settings(&self, mut settings: Settings) {
        settings.normalize();
        RateLimiterServiceImpl::global().set_limit(settings.effective_limit_bytes());
        *self.settings.write() = settings;
    }

    pub fn pause_download(&self, id: DownloadId) {
        QueueServiceTrait::pause_download(self, id);
    }

    pub fn resume_download(self: &Arc<Self>, id: DownloadId) {
        QueueServiceTrait::resume_download(self, id);
    }

    pub fn delete_download(&self, id: DownloadId, delete_file: bool) {
        QueueServiceTrait::delete_download(self, id, delete_file);
    }

    pub fn pause_all(&self) {
        QueueServiceTrait::pause_all(self);
    }

    pub fn resume_all(self: &Arc<Self>) {
        QueueServiceTrait::resume_all(self);
    }

    pub fn get_all_snapshots(&self) -> Vec<DownloadSnapshot> {
        QueueServiceTrait::get_all_snapshots(self)
    }

    pub fn save_segments(&self, download_id: DownloadId, segments_data: &[SegmentItem]) -> Result<()> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DatabaseException::LockError("Poisoned DB mutex".into()))?;
        SegmentItem::save_all(&mut conn, download_id, segments_data)
    }

    pub fn get_segments(&self, download_id: DownloadId) -> Result<Vec<SegmentItem>> {
        let mut conn = self
            .conn
            .lock()
            .map_err(|_| DatabaseException::LockError("Poisoned DB mutex".into()))?;
        SegmentItem::for_download(&mut conn, download_id)
    }
}

fn persist_segments(
    conn: &mut diesel::sqlite::SqliteConnection,
    download_id: DownloadId,
    status: DownloadStatus,
    segments: &[DownloadSegment],
) {
    if matches!(status, DownloadStatus::Completed | DownloadStatus::Error) {
        let _ = SegmentItem::delete_for_download(conn, download_id);
        return;
    }
    if segments.is_empty() {
        return;
    }
    let rows: Vec<SegmentItem> = segments
        .iter()
        .map(|s| SegmentItem {
            segment_id: 0,
            download_id,
            segment_index: s.segment_id as i32,
            start_offset: s.start_offset as i64,
            end_offset: s.end_offset as i64,
            downloaded_bytes: s.downloaded_bytes as i64,
            is_completed: s.is_completed,
        })
        .collect();
    let _ = SegmentItem::save_all(conn, download_id, &rows);
}

fn segment_from_row(row: SegmentItem) -> DownloadSegment {
    DownloadSegment {
        segment_id: row.segment_index as u32,
        start_offset: row.start_offset.max(0) as u64,
        end_offset: row.end_offset.max(0) as u64,
        downloaded_bytes: row.downloaded_bytes.max(0) as u64,
        is_active: false,
        is_completed: row.is_completed,
    }
}

impl QueueServiceTrait for QueueServiceImpl {
    fn subscribe(&self) -> broadcast::Receiver<DownloadSnapshot> {
        self.event_tx.subscribe()
    }

    fn pause_download(&self, id: DownloadId) {
        if let Some(lt) = self.torrent_id(id) {
            TorrentServiceImpl::pause(lt);
            return;
        }
        if let Some(m) = self.tasks.read().get(&id) {
            m.task.pause();
            if let Ok(mut conn) = self.conn.lock() {
                let _ = DownloadItem::update_status(&mut conn, id, DownloadStatus::Paused);
            }
        }
    }

    fn resume_download(self: &Arc<Self>, id: DownloadId) {
        if let Some(lt) = self.torrent_id(id) {
            TorrentServiceImpl::resume(lt);
            return;
        }
        let task_opt = self.tasks.read().get(&id).map(|m| Arc::clone(&m.task));
        if let Some(task) = task_opt {
            if matches!(task.status(), DownloadStatus::Downloading | DownloadStatus::Completed) {
                return;
            }
            // Through the queue, so the simultaneous-download limit holds.
            task.mark_queued();
            self.ready.write().insert(id);
            if let Ok(mut conn) = self.conn.lock() {
                let _ = DownloadItem::update_status(&mut conn, id, DownloadStatus::Queued);
            }
            self.fill_free_slots();
        }
    }

    fn delete_download(&self, id: DownloadId, delete_file: bool) {
        if let Some(t) = self.torrents.write().remove(&id) {
            if t.lt_id >= 0 {
                TorrentServiceImpl::remove(t.lt_id, delete_file);
            }
            if let Ok(mut conn) = self.conn.lock() {
                let _ = DownloadItem::delete(&mut conn, id);
                let _ = TagItem::delete_for_download(&mut conn, id);
            }
            self.tags.write().remove(&id);
            return;
        }
        let task_opt = self.tasks.write().remove(&id);
        if let Some(m) = task_opt {
            let done = m.task.status() == DownloadStatus::Completed;
            m.task.pause();
            if delete_file && m.task.destination().exists() {
                let _ = std::fs::remove_file(&m.task.destination());
            }
            if !done {
                // A half-finished file is no use once its entry is gone; wait until it's closed.
                crate::services::spawn(async move {
                    if let Some(h) = m.handle {
                        let _ = h.await;
                    }
                    m.task.remove_partial_files();
                });
            }
        }
        if let Ok(mut conn) = self.conn.lock() {
            let _ = DownloadItem::delete(&mut conn, id);
            let _ = TagItem::delete_for_download(&mut conn, id);
        }
        self.tags.write().remove(&id);
    }

    fn pause_all(&self) {
        for t in self.torrents.read().values() {
            if t.lt_id >= 0 {
                TorrentServiceImpl::pause(t.lt_id);
            }
        }
        let tasks = self.tasks.read();
        for m in tasks.values() {
            m.task.pause();
            if let Ok(mut conn) = self.conn.lock() {
                let _ = DownloadItem::update_status(&mut conn, m.task.id, DownloadStatus::Paused);
            }
        }
    }

    fn resume_all(self: &Arc<Self>) {
        for t in self.torrents.read().values() {
            if t.lt_id >= 0 {
                TorrentServiceImpl::resume(t.lt_id);
            }
        }
        let skipped = self.skipped.read().clone();
        let ids: Vec<DownloadId> = self.tasks.read().keys().copied().filter(|id| !skipped.contains(id)).collect();
        *self.stop_sign.write() = None;
        for id in ids {
            self.resume_download(id);
        }
    }

    fn get_all_snapshots(&self) -> Vec<DownloadSnapshot> {
        let mut all: Vec<DownloadSnapshot> = self.tasks.read().values().map(|m| m.task.get_snapshot()).collect();
        all.extend(self.torrent_snapshots());
        all
    }
}

/// A path to an existing .torrent file on this computer.
pub(crate) fn is_local_torrent(s: &str) -> bool {
    let s = s.trim();
    s.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(s).is_file()
}

/// Name to show before libtorrent has the metadata.
pub(crate) fn torrent_display_name(source: &str, original: &str) -> String {
    if let Some(dn) = source
        .strip_prefix("magnet:?")
        .and_then(|q| q.split('&').find_map(|kv| kv.strip_prefix("dn=")))
    {
        let decoded = urlencoding::decode(&dn.replace('+', " ")).map(|c| c.into_owned()).unwrap_or_else(|_| dn.to_string());
        if !decoded.trim().is_empty() {
            return decoded;
        }
    }
    if source.starts_with("magnet:") {
        return "Magnet link (fetching metadata…)".to_string();
    }
    std::path::Path::new(original.split(['?', '#']).next().unwrap_or(original))
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Torrent".to_string())
}

/// "report.pdf" -> "report 2026-11-28.pdf".
pub(crate) fn with_date(name: &str) -> String {
    let date = chrono::Local::now().format("%Y-%m-%d");
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{} {}.{}", stem, date, ext),
        _ => format!("{} {}", name, date),
    }
}

/// Runs the configured virus scanner on a finished file (detached; result goes to the log).
pub(crate) fn scan_file(av: &crate::config::AntivirusSettings, file: &str) {
    let args: Vec<String> = split_args(&av.arguments).into_iter().map(|a| a.replace("%f", file)).collect();
    let program = av.program.trim().to_string();
    let file = file.to_string();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(&program);
        cmd.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // no console window
        }
        match cmd.output() {
            Ok(out) if out.status.success() => info!("Virus scan passed: {}", file),
            Ok(out) => tracing::warn!("Virus scan reported a problem ({}): {}", out.status, file),
            Err(e) => tracing::warn!("Couldn't run the virus scanner {}: {}", program, e),
        }
    });
}

/// Splits a command line on spaces, keeping "quoted parts" together.
pub(crate) fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
pub(crate) mod arg_tests {
    #[test]
    fn splits_quoted_args() {
        assert_eq!(super::split_args(r#"-Scan -File "%f""#), vec!["-Scan", "-File", "%f"]);
        assert_eq!(super::split_args(r#""a b" c"#), vec!["a b", "c"]);
    }
}

/// Moves a finished file into `folder` (a free "name (1).ext" if taken). Works across
/// drives (copy, then delete). Returns the new path, or None if nothing moved.
async fn move_finished(task: &DownloadServiceImpl, folder: &str) -> Option<PathBuf> {
    let folder = folder.trim();
    if folder.is_empty() {
        return None;
    }
    let from = task.destination();
    let dir = PathBuf::from(folder);
    if from.parent() == Some(dir.as_path()) || !from.is_file() {
        return None;
    }
    let name = from.file_name()?.to_owned();
    let to = tokio::task::spawn_blocking(move || -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&dir)?;
        let mut to = dir.join(&name);
        let stem = to.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = to.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
        let mut n = 1;
        while to.exists() {
            to = dir.join(format!("{} ({}){}", stem, n, ext));
            n += 1;
        }
        if std::fs::rename(&from, &to).is_err() {
            std::fs::copy(&from, &to)?;
            std::fs::remove_file(&from)?;
        }
        Ok(to)
    })
    .await;
    match to {
        Ok(Ok(to)) => {
            info!("Moved finished file to {}", to.display());
            task.set_destination(to.clone());
            Some(to)
        }
        Ok(Err(e)) => {
            tracing::warn!("Couldn't move the finished file to {}: {}", folder, e);
            None
        }
        Err(_) => None,
    }
}

/// Runs the user's "when a download finishes" program (detached).
fn run_on_finish(a: &crate::config::AutomationSettings, path: &str, name: &str, url: &str) {
    let program = a.run_on_finish.trim().to_string();
    if program.is_empty() {
        return;
    }
    let args: Vec<String> = split_args(&a.run_on_finish_args)
        .into_iter()
        .map(|x| x.replace("%f", path).replace("%n", name).replace("%u", url))
        .collect();
    std::thread::spawn(move || {
        let mut cmd = std::process::Command::new(&program);
        cmd.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if let Err(e) = cmd.spawn() {
            tracing::warn!("Couldn't run {}: {}", program, e);
        }
    });
}

/// "203.0.113.5:6881", "[2001:db8::1]:6881" or a bare address -> the address text.
pub(crate) fn peer_ip(address: &str) -> Option<String> {
    let a = address.trim();
    if let Ok(sa) = a.parse::<std::net::SocketAddr>() {
        return Some(sa.ip().to_string());
    }
    a.trim_start_matches('[').trim_end_matches(']').parse::<std::net::IpAddr>().ok().map(|ip| ip.to_string())
}

#[cfg(test)]
mod peer_ip_tests {
    use super::peer_ip;

    #[test]
    fn reads_peer_addresses() {
        assert_eq!(peer_ip("203.0.113.5:6881").as_deref(), Some("203.0.113.5"));
        assert_eq!(peer_ip("[2001:db8::1]:6881").as_deref(), Some("2001:db8::1"));
        assert_eq!(peer_ip(" 198.51.100.7 ").as_deref(), Some("198.51.100.7"));
        assert_eq!(peer_ip("not an ip"), None);
    }
}

/// "C:\\…\\Preview - movie.mp4" next to the download.
fn preview_link(dest: &std::path::Path) -> PathBuf {
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "download".into());
    dest.with_file_name(format!("Preview - {}", name))
}

/// Deletes the preview link once the real file exists (a player may still hold it open;
/// then it stays until the next preview).
pub(crate) fn remove_preview_link(dest: &std::path::Path) {
    let link = preview_link(dest);
    if link.is_file() {
        let _ = std::fs::remove_file(link);
    }
}

#[cfg(test)]
mod macro_tests {
    use super::expand_folder_macros;

    #[test]
    fn expands_folder_macros() {
        let out = expand_folder_macros("D:\\dl\\%server%\\%content_type%", "https://files.example.org/a/b.mp4", "b.mp4");
        assert_eq!(out, "D:\\dl\\files.example.org\\Video");
        assert_eq!(expand_folder_macros("D:\\plain", "https://x/y", "y"), "D:\\plain");
        let y = chrono::Local::now().format("%Y").to_string();
        assert!(expand_folder_macros("%year%-%month%", "https://x/y", "y").starts_with(&y));
    }
}
