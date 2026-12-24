// Release builds are GUI programs (no console window); debug keeps the console for logs.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use idm_lib::config::Config;

use idm_lib::services::{decode_idr_request, get_runtime, is_downloadable, is_open_request, request_window, OPEN_REQUEST, single_instance, spawn, PlatformServiceImpl, PlatformServiceTrait, QueueServiceImpl};
use idm_lib::ui::IcedApp;
use std::sync::Arc;
use tracing::info;
use tracing_subscriber::layer::SubscriberExt;

fn main() -> anyhow::Result<()> {
    // 0. Initialize global async runtime & enter guard on main thread
    let rt = get_runtime();
    let _rt_guard = rt.enter();

    // 1. Parse command-line arguments (supports browser idr:// handoff)
    let args: Vec<String> = std::env::args().collect();
    let mut forwarded_url: Option<String> = None;

    // `--build-info`: what this binary was compiled with, for packaging checks (pack.ps1
    // refuses an exe without torrent support). Exits before the single-instance handoff.
    if args.get(1).map(String::as_str) == Some("--build-info") {
        print!("{}", idm_lib::build_info());
        return Ok(());
    }

    if args.len() > 1 {
        let arg = &args[1];
        if decode_idr_request(arg).is_some_and(|(url, _)| is_downloadable(&url)) {
            forwarded_url = Some(arg.clone());
        }
    }

    // 2. Windows Single-Instance Guard & IPC Handoff
    if single_instance::another_instance_is_running() {
        // Without a link, the running copy shows its window (it may be in the tray).
        if !single_instance::send_url_to_running_instance(forwarded_url.as_deref().unwrap_or(OPEN_REQUEST)) {
            eprintln!("RIDE is already running but didn't answer.");
        }
        return Ok(());
    }

    // 3. Setup Logging
    let log_dir = Config::app_data_dir().join("logs");
    let _ = std::fs::create_dir_all(&log_dir);
    let early = Config::load().get();
    // Options › Advanced › Logs: drop old log files, and log everything only when asked.
    let keep = std::time::Duration::from_secs(86_400 * early.log_keep_days.max(1) as u64);
    for e in std::fs::read_dir(&log_dir).into_iter().flatten().flatten() {
        let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.elapsed().ok()).is_some_and(|age| age > keep);
        if old && e.path().is_file() {
            let _ = std::fs::remove_file(e.path());
        }
    }
    let level = if early.debug_log { tracing_subscriber::filter::LevelFilter::DEBUG } else { tracing_subscriber::filter::LevelFilter::INFO };
    let file_appender = tracing_appender::rolling::never(&log_dir, "idr.log");
    let (non_blocking, _guard) = tracing_appender::non_blocking(file_appender);

    let subscriber = tracing_subscriber::registry()
        .with(level)
        .with(tracing_subscriber::fmt::layer().with_writer(std::io::stdout))
        .with(tracing_subscriber::fmt::layer().with_writer(non_blocking).with_ansi(false));

    tracing::subscriber::set_global_default(subscriber)
        .expect("Failed to set global tracing subscriber");

    info!("Starting RIDE — Native Rust + Iced Architecture");

    // 4. Initialize Configuration & Persistence using database connection from utils
    let config = Config::load();
    let settings = config.get();

    let mut db_conn = idm_lib::utils::connect_default_sqlite()
        .expect("Failed to open SQLite connection from utils");
    idm_lib::model::database::init_schema(&mut db_conn)
        .expect("Failed to initialize database schema");
    let conn = Arc::new(std::sync::Mutex::new(db_conn));
    info!("Initialized SQLite database connection from utils and schema from model");

    // Make idr:// links from the browser extension open this copy of the app.
    PlatformServiceImpl.ensure_url_handler();

    // 5. Initialize Core Download Queue
    let queue_manager = QueueServiceImpl::new(conn, settings);
    info!("Initialized Core QueueServiceImpl and FIFO Scheduler");

    // 6. Start IPC Pipe Server to receive links from browser extensions
    let qm_ipc = Arc::clone(&queue_manager);
    single_instance::start_server(move |url: String| {
        let qm = Arc::clone(&qm_ipc);
        if is_open_request(&url) {
            request_window();
        } else if let Some((clean_url, request)) = decode_idr_request(&url).filter(|(u, _)| is_downloadable(u)) {
            info!("Received URL from IPC named pipe: {}", clean_url);
            spawn(async move {
                let _ = qm.add_download_with(&clean_url, None, None, true, request).await;
            });
        }
    });

    // macOS: idr:// while this copy is already running arrives as kAEGetURL, not argv.
    #[cfg(target_os = "macos")]
    idm_lib::macos_open_url::register(Arc::clone(&queue_manager));

    // 7. Handle initial forwarded URL if any
    if let Some(url) = forwarded_url {
        let qm_initial = Arc::clone(&queue_manager);
        spawn(async move {
            if let Some((url, request)) = decode_idr_request(&url) {
                let _ = qm_initial.add_download_with(&url, None, None, true, request).await;
            }
        });
    }

    // 8. Web interface (Options › Web interface), if turned on
    {
        use idm_lib::services::{SecretServiceImpl, SecretServiceTrait, WebUiServiceImpl, WebUiServiceTrait};
        let web = idm_lib::config::Config::load().get().web_ui;
        if web.enabled {
            let pw = SecretServiceImpl.get(idm_lib::config::SECRET_WEB_UI, web.username.trim());
            if let Err(e) = WebUiServiceImpl::global().apply(Arc::clone(&queue_manager), &web, pw) {
                tracing::warn!("Web interface not started: {}", e);
            }
        }
    }

    // 8a. Click'n'Load listener (Options › Link grabber)
    if idm_lib::config::Config::load().get().click_n_load {
        use idm_lib::services::{ClickNLoadServiceImpl, ClickNLoadServiceTrait};
        ClickNLoadServiceImpl::global().set_enabled(true);
    }

    // 8b. Launch Native Iced Desktop UI
    info!("Launching Iced Native GUI");
    let qm_ui = Arc::clone(&queue_manager);

    iced::application(
        IcedApp::title,
        IcedApp::update,
        IcedApp::view,
    )
    .theme(IcedApp::theme)
    .default_font(idm_lib::ui::app::ui_default_font())
    .scale_factor(IcedApp::scale_factor)
    .subscription(IcedApp::subscription)
    .window(iced::window::Settings {
        // A classic download-manager window size; fits 1366x768 and 1080p at 125% scaling.
        size: iced::Size::new(1000.0, 620.0),
        min_size: Some(iced::Size::new(820.0, 500.0)),
        position: iced::window::Position::Centered,
        // The app decides what closing means (hide to tray or exit); see ui::app.
        exit_on_close_request: false,
        icon: iced::window::icon::from_file_data(include_bytes!("../assets/icons/logo.png"), None).ok(),
        ..Default::default()
    })
    .run_with(move || IcedApp::new(qm_ui))?;

    info!("RIDE cleanly shut down");
    Ok(())
}
