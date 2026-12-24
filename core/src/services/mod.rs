// -----------------------------------------------------------------------------
// Global Tokio Runtime & Async Task Dispatching
// -----------------------------------------------------------------------------

use std::future::Future;
use std::sync::OnceLock;
use tokio::runtime::Runtime;
use tokio::task::JoinHandle;

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

pub fn get_runtime() -> &'static Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("idm-worker")
            .build()
            .expect("Failed to initialize multi-threaded Tokio runtime")
    })
}

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    get_runtime().spawn(future)
}

// -----------------------------------------------------------------------------
// Service traits: `<name>_service.rs` holds `<Name>ServiceTrait`.
// -----------------------------------------------------------------------------
pub mod browser_extension_service;
pub mod dash_service;
pub mod download_service;
pub mod fast_ops_service;
pub mod grabber_service;
pub mod hls_service;
pub mod ipc_service;
pub mod network_service;
pub mod platform_service;
pub mod queue_service;
pub mod rate_limiter_service;
pub mod click_n_load_service;
pub mod extract_service;
pub mod link_grabber_service;
pub mod rss_service;
pub mod search_service;
pub mod update_service;
pub mod video_site_service;
pub mod web_ui_service;
pub mod scheduler_service;
pub mod secret_service;
pub mod speed_meter_service;
pub mod stats_service;
pub mod torrent_service;

pub use browser_extension_service::*;
pub use dash_service::*;
pub use download_service::*;
pub use fast_ops_service::*;
pub use grabber_service::*;
pub use hls_service::*;
pub use ipc_service::*;
pub use network_service::*;
pub use platform_service::*;
pub use queue_service::*;
pub use rate_limiter_service::*;
pub use click_n_load_service::*;
pub use extract_service::*;
pub use link_grabber_service::*;
pub use rss_service::*;
pub use search_service::*;
pub use update_service::*;
pub use video_site_service::*;
pub use web_ui_service::*;
pub use scheduler_service::*;
pub use secret_service::*;
pub use speed_meter_service::*;
pub use stats_service::*;
pub use torrent_service::*;

// -----------------------------------------------------------------------------
// Implementations: `impl/<name>_service_impl.rs` holds `<Name>ServiceImpl`.
// -----------------------------------------------------------------------------
pub mod r#impl;

pub use r#impl::*;
pub use r#impl::ipc_service_impl::single_instance;

// Enums used by the services live in constants/.
pub use crate::constants::{Priority, TorrentStatus, TrackerState};
