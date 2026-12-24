//! Shared by the integration tests: a private app-data folder, a queue on its own database,
//! and the fake yt-dlp.
use idm_lib::config::Settings;
use idm_lib::model::DownloadStatus;
use idm_lib::services::{DownloadSnapshot, QueueServiceImpl};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Points the app's data folder at a temporary one, so tests never touch real downloads.
pub fn app_data() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("ride-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("APPDATA", &dir);
        dir
    })
}

/// An empty folder for one test.
pub fn folder() -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let dir = app_data().join(format!("t{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Puts the fake yt-dlp where Get yt-dlp would, and something that answers like FFmpeg, which
/// would be downloaded otherwise. A real FFmpeg next to the tests is used first.
pub fn install_yt_dlp() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let tools = app_data().join("RIDE").join("tools");
        std::fs::create_dir_all(&tools).unwrap();
        let exe = tools.join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" });
        // Appears complete or not at all: a test that finds none would download the real one.
        let built = tools.join("building.exe");
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/support/fake_yt_dlp.rs");
        let out = std::process::Command::new(std::env::var_os("RUSTC").unwrap_or("rustc".into())).arg(source).arg("-o").arg(&built).output().expect("rustc runs");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        std::fs::copy(&built, tools.join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" })).unwrap();
        std::fs::rename(&built, &exe).unwrap();
    });
}

pub fn open_queue(dir: &Path, settings: Settings) -> Arc<QueueServiceImpl> {
    let mut conn = idm_lib::utils::connect_sqlite(&dir.join("test.db")).unwrap();
    idm_lib::model::database::init_schema(&mut conn).unwrap();
    QueueServiceImpl::new(Arc::new(Mutex::new(conn)), settings)
}

pub fn queue(dir: &Path) -> Arc<QueueServiceImpl> {
    let settings = Settings { download_dir: dir.to_string_lossy().into_owned(), ..Default::default() };
    open_queue(dir, settings)
}

pub fn snapshot(q: &QueueServiceImpl, id: i64) -> DownloadSnapshot {
    q.get_all_snapshots().into_iter().find(|s| s.id == id).expect("download is listed")
}

/// Waits (up to 20 s) until `check` is true.
pub async fn until(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(start.elapsed() < Duration::from_secs(20), "timed out waiting for: {what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

pub async fn until_status(q: &QueueServiceImpl, id: i64, status: DownloadStatus) -> DownloadSnapshot {
    let start = Instant::now();
    loop {
        let s = snapshot(q, id);
        if s.status == status {
            return s;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "wanted {status:?}, still {s:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// One request a test server received.
pub struct Request {
    pub method: String,
    pub path: String,
    pub headers: String,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().filter_map(|l| l.split_once(':')).find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.trim())
    }
}

/// What it answers: status line, header lines, body.
pub struct Reply(pub &'static str, pub Vec<String>, pub Vec<u8>);

pub fn page(html: &str) -> Reply {
    Reply("200 OK", vec!["Content-Type: text/html; charset=utf-8".into()], html.as_bytes().to_vec())
}

pub fn file(body: &[u8]) -> Reply {
    Reply("200 OK", vec!["Content-Type: application/octet-stream".into()], body.to_vec())
}

pub fn not_found() -> Reply {
    Reply("404 Not Found", vec![], vec![])
}

/// A small web server on this computer. Returns its address, "http://127.0.0.1:port".
/// The fake yt-dlp comes along: the app asks it about pages with a player, and would download the real one.
pub async fn serve(answer: impl Fn(&Request) -> Reply + Send + Sync + 'static) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    install_yt_dlp();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let answer = Arc::new(answer);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let answer = Arc::clone(&answer);
            tokio::spawn(async move {
                let mut raw = Vec::new();
                let mut buf = [0u8; 4096];
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(n) if n > 0 => raw.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let (first, headers) = text.split_once("\r\n").unwrap();
                let mut first = first.split(' ');
                let request = Request { method: first.next().unwrap().into(), path: first.next().unwrap().into(), headers: headers.into() };
                let Reply(status, headers, body) = answer(&request);
                let mut head = format!("HTTP/1.1 {status}\r\nConnection: close\r\n");
                if !headers.iter().any(|h| h.to_ascii_lowercase().starts_with("content-length")) {
                    head += &format!("Content-Length: {}\r\n", body.len());
                }
                for h in headers {
                    head += &format!("{h}\r\n");
                }
                let _ = socket.write_all((head + "\r\n").as_bytes()).await;
                if request.method != "HEAD" {
                    let _ = socket.write_all(&body).await;
                }
                let _ = socket.shutdown().await;
            });
        }
    });
    address
}
