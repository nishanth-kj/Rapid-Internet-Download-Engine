use crate::config::{IPC_BUFFER_SIZE, IPC_RETRY_COUNT, IPC_RETRY_DELAY};
use crate::services::IpcServiceTrait;
use tracing::{error, info};
/// The single-instance lock and URL handoff for the current OS.
#[cfg(windows)]
pub use windows as single_instance;
#[cfg(unix)]
pub use unix as single_instance;
#[cfg(not(any(windows, unix)))]
pub use other as single_instance;

pub const MUTEX_NAME: &str = "RIDE_SingleInstance_Mutex";
pub const PIPE_NAME: &str = r"\\.\pipe\RIDE_IPC";

/// What a second start without a link, and the extension's Open button, send: show the window.
pub const OPEN_REQUEST: &str = "idr://open";

pub fn is_open_request(raw: &str) -> bool {
    raw.trim().trim_end_matches('/').eq_ignore_ascii_case(OPEN_REQUEST)
}

static SHOW_WINDOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks the UI to bring the window back (from the tray).
pub fn request_window() {
    SHOW_WINDOW.store(true, std::sync::atomic::Ordering::SeqCst);
}

/// True once after each [`request_window`].
pub fn take_window_request() -> bool {
    SHOW_WINDOW.swap(false, std::sync::atomic::Ordering::SeqCst)
}

/// True for what the app can download: web links, magnets and .torrent files on this computer.
/// Anything else on the command line (an option, a typo) is not a download.
pub fn is_downloadable(address: &str) -> bool {
    let a = address.trim().to_ascii_lowercase();
    ["http://", "https://", "magnet:?"].iter().any(|p| a.len() > p.len() && a.starts_with(p)) || crate::services::r#impl::queue_service_impl::is_local_torrent(address)
}

/// An idr:// hand-off with what the browser sent along: `idr://<url>&idr_ref=<page>&idr_cookie=<cookies>`
/// (each part percent-encoded, so a raw `&` only separates them). Older extensions send just the URL.
pub fn decode_idr_request(raw: &str) -> Option<(String, crate::services::RequestDetails)> {
    let clean = raw.trim();
    let Some(rest) = clean.strip_prefix("idr://") else { return Some((clean.to_string(), Default::default())) };
    let mut parts = rest.split('&');
    let url = urlencoding::decode(parts.next()?).ok()?.into_owned();
    let mut details = crate::services::RequestDetails::default();
    for p in parts {
        let (k, v) = p.split_once('=').unwrap_or((p, ""));
        let v = urlencoding::decode(v).map(|s| s.into_owned()).unwrap_or_default();
        match k {
            "idr_ref" if v.starts_with("http") => details.referer = Some(v),
            "idr_cookie" if !v.is_empty() => details.cookies = Some(v),
            _ => {}
        }
    }
    Some((url, details))
}

pub fn decode_idr_url(raw: &str) -> Option<String> {
    let clean = raw.trim();
    if let Some(rest) = clean.strip_prefix("idr://") {
        decode_idr_request(clean).map(|(u, _)| u).filter(|_| !rest.is_empty())
    } else {
        Some(clean.to_string())
    }
}

/// Single-instance lock and URL hand-off (named pipe on Windows, Unix socket elsewhere).
#[derive(Debug, Default, Clone, Copy)]
pub struct IpcServiceImpl;

impl IpcServiceTrait for IpcServiceImpl {
    fn decode_idr_url(&self, raw: &str) -> Option<String> {
        decode_idr_url(raw)
    }

    fn another_instance_is_running(&self) -> bool {
        single_instance::another_instance_is_running()
    }

    fn send_url_to_running_instance(&self, url: &str) -> bool {
        single_instance::send_url_to_running_instance(url)
    }
}

#[cfg(windows)]
pub mod windows {
    use super::*;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use tokio::io::AsyncReadExt;
    use tokio::net::windows::named_pipe::ServerOptions;
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;

    static SINGLE_INSTANCE_HANDLE: AtomicIsize = AtomicIsize::new(0);

    pub fn another_instance_is_running() -> bool {
        let wide: Vec<u16> = OsStr::new(super::MUTEX_NAME)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();

        unsafe {
            let handle = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
            if handle.is_null() {
                return false;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(handle);
                true
            } else {
                SINGLE_INSTANCE_HANDLE.store(handle as isize, Ordering::SeqCst);
                false
            }
        }
    }

    pub fn send_url_to_running_instance(url: &str) -> bool {
        use std::io::Write;
        for _ in 0..IPC_RETRY_COUNT {
            if let Ok(mut pipe) = std::fs::OpenOptions::new().write(true).open(super::PIPE_NAME) {
                let _ = pipe.write_all(url.as_bytes());
                let _ = pipe.flush();
                return true;
            }
            std::thread::sleep(IPC_RETRY_DELAY);
        }
        false
    }

    pub fn start_server<F>(callback: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        std::thread::spawn(move || {
            let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
                Ok(r) => r,
                Err(e) => {
                    error!("Failed to build tokio runtime for IPC: {}", e);
                    return;
                }
            };

            rt.block_on(async move {
                let mut server = match ServerOptions::new().first_pipe_instance(true).create(super::PIPE_NAME) {
                    Ok(s) => s,
                    Err(e) => {
                        error!("Failed to create IPC pipe server: {}", e);
                        return;
                    }
                };

                loop {
                    if let Ok(()) = server.connect().await {
                        let mut buf = Vec::new();
                        let mut temp = [0u8; IPC_BUFFER_SIZE];
                        loop {
                            match server.read(&mut temp).await {
                                Ok(0) => break,
                                Ok(n) => buf.extend_from_slice(&temp[..n]),
                                Err(_) => break,
                            }
                        }

                        if let Ok(msg) = String::from_utf8(buf) {
                            if !msg.is_empty() {
                                info!("IPC server received URL: {}", msg);
                                callback(msg);
                            }
                        }
                    }

                    match ServerOptions::new().create(super::PIPE_NAME) {
                        Ok(next) => server = next,
                        Err(e) => {
                            error!("Failed to re-create IPC pipe server: {}", e);
                            break;
                        }
                    }
                }
            });
        });
    }
}

/// macOS and Linux: a Unix socket in the user's runtime folder. A second launch that can
/// connect hands its URL over and exits; the first instance owns (and recreates) the socket.
#[cfg(unix)]
pub mod unix {
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;

    fn socket_path() -> PathBuf {
        let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
        dir.join(format!("ride-{}.sock", user))
    }

    pub fn another_instance_is_running() -> bool {
        UnixStream::connect(socket_path()).is_ok()
    }

    pub fn send_url_to_running_instance(url: &str) -> bool {
        for _ in 0..IPC_RETRY_COUNT {
            if let Ok(mut s) = UnixStream::connect(socket_path()) {
                return s.write_all(url.as_bytes()).is_ok();
            }
            std::thread::sleep(IPC_RETRY_DELAY);
        }
        false
    }

    pub fn start_server<F>(callback: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
        let path = socket_path();
        // A leftover socket from a crashed run would block bind().
        let _ = std::fs::remove_file(&path);
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                error!("Couldn't open the single-instance socket {}: {}", path.display(), e);
                return;
            }
        };
        info!("IPC socket listening at {}", path.display());
        std::thread::Builder::new()
            .name("ipc-socket".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    let mut buf = Vec::with_capacity(IPC_BUFFER_SIZE);
                    let mut limited = stream.take((IPC_BUFFER_SIZE * 64) as u64);
                    if limited.read_to_end(&mut buf).is_ok() {
                        let url = String::from_utf8_lossy(&buf).trim().to_string();
                        if !url.is_empty() {
                            info!("IPC socket received URL: {}", url);
                            callback(url);
                        }
                    }
                }
            })
            .ok();
    }
}

/// Other targets: no single-instance support.
#[cfg(not(any(windows, unix)))]
pub mod other {
    pub fn another_instance_is_running() -> bool {
        false
    }
    pub fn send_url_to_running_instance(_url: &str) -> bool {
        false
    }
    pub fn start_server<F>(_callback: F)
    where
        F: Fn(String) + Send + Sync + 'static,
    {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_requests_are_not_downloads() {
        for r in ["idr://open", "idr://open/", " IDR://OPEN "] {
            assert!(is_open_request(r), "{r}");
        }
        assert!(!is_open_request("idr://https%3A%2F%2Fopen.example"));
        assert!(is_downloadable("https://f.example/a") && is_downloadable("magnet:?xt=urn:btih:abc"));
        for a in ["open", "--minimized", "https://", "C:/none.torrent", "file:///c:/x", ""] {
            assert!(!is_downloadable(a), "{a}");
        }
        request_window();
        assert!(take_window_request() && !take_window_request());
    }

    #[test]
    fn decodes_browser_extras() {
        let (u, d) = decode_idr_request("idr://https%3A%2F%2Ff.example%2Fa.rar%3Fx%3D1%26y%3D2&idr_ref=https%3A%2F%2Fsite.example%2Fp&idr_cookie=a%3D1%3B%20b%3D2").unwrap();
        assert_eq!(u, "https://f.example/a.rar?x=1&y=2");
        assert_eq!(d.referer.as_deref(), Some("https://site.example/p"));
        assert_eq!(d.cookies.as_deref(), Some("a=1; b=2"));
        let (u, d) = decode_idr_request("idr://https%3A%2F%2Ff.example%2Fa.zip").unwrap();
        assert_eq!(u, "https://f.example/a.zip");
        assert!(d.is_empty());
        assert_eq!(decode_idr_url("idr://https%3A%2F%2Ff.example%2Fa.zip").as_deref(), Some("https://f.example/a.zip"));
    }
}
