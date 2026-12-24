//! Opens every screen of the app and saves a picture of each, to look for broken layouts:
//!
//! `cargo run --example ui_screens -- <folder> [light|dark] [language] [width] [height] [zoom]`
//!
//! It uses `<folder>\data` for its settings and list, downloads only from a server inside this
//! program, and draws its window outside the desktop. It doesn't touch the running app: no
//! single-instance hand-off, no idr:// registration.

use iced::{window, Task};
use idm_lib::constants::LinkState;
use idm_lib::services::{GrabbedLink, QueueServiceImpl, RequestDetails, SearchResult};
use idm_lib::ui::app::{DetailsTab, MainTab, MenuKind, Message, OptionsTab, PromptKind};
use idm_lib::ui::prefs::UiPrefs;
use idm_lib::ui::theme::ThemeMode;
use idm_lib::ui::IcedApp;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

/// One picture: its name, the messages that lead there, and whether their tasks may run
/// (opening a dialog can read the clipboard, which must not end up in a picture).
struct Step(String, Vec<Message>, bool);

#[derive(Debug, Clone)]
enum Event {
    App(Message),
    Window(window::Id),
    Next,
    Take(String),
    Taken(String, window::Screenshot),
}

struct Walk {
    app: IcedApp,
    steps: VecDeque<Step>,
    window: Option<window::Id>,
    folder: PathBuf,
    size: iced::Size,
}

fn wait(ms: u64, then: Event) -> Task<Event> {
    Task::perform(tokio::time::sleep(Duration::from_millis(ms)), move |_| then.clone())
}

impl Walk {
    fn view(&self) -> iced::Element<'_, Event> {
        self.app.view().map(Event::App)
    }

    fn update(&mut self, event: Event) -> Task<Event> {
        match event {
            Event::App(m) => self.app.update(m).map(Event::App),
            Event::Window(id) => {
                self.window = Some(id);
                Task::batch([window::resize(id, self.size), wait(4000, Event::Next)])
            }
            Event::Next => {
                let Some(Step(name, messages, run)) = self.steps.pop_front() else { std::process::exit(0) };
                let mut tasks = vec![wait(450, Event::Take(name))];
                for m in messages {
                    let t = self.app.update(m);
                    if run {
                        tasks.push(t.map(Event::App));
                    }
                }
                Task::batch(tasks)
            }
            Event::Take(name) => match self.window {
                Some(id) => window::screenshot(id).map(move |s| Event::Taken(name.clone(), s)),
                None => Task::none(),
            },
            Event::Taken(name, s) => {
                let file = self.folder.join(format!("{name}.png"));
                if let Err(e) = image::save_buffer(&file, &s.bytes, s.size.width, s.size.height, image::ColorType::Rgba8) {
                    eprintln!("{}: {e}", file.display());
                }
                self.update(Event::Next)
            }
        }
    }
}

/// Small file, never-ending file, and 404.
fn server() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a free port");
    let site = format!("http://{}", listener.local_addr().expect("address"));
    std::thread::spawn(move || {
        for mut s in listener.incoming().flatten() {
            std::thread::spawn(move || {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let ask = String::from_utf8_lossy(&buf[..n]).to_string();
                let head = |code: &str, len: u64| format!("HTTP/1.1 {code}\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n");
                let _ = if ask.contains("/missing") {
                    s.write_all(head("404 Not Found", 0).as_bytes())
                } else if ask.contains("/slow") {
                    let _ = s.write_all(head("200 OK", 800_000_000).as_bytes());
                    while !ask.starts_with("HEAD") && s.write_all(&[7; 20_000]).is_ok() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Ok(())
                } else {
                    let _ = s.write_all(head("200 OK", 50_000).as_bytes());
                    if ask.starts_with("HEAD") { Ok(()) } else { s.write_all(&[7; 50_000]) }
                };
            });
        }
    });
    site
}

fn grabbed(name: &str, size: Option<u64>, package: &str, state: LinkState, error: Option<&str>) -> GrabbedLink {
    GrabbedLink {
        url: format!("https://files.example.com/{name}"),
        filename: name.into(),
        size,
        host: "files.example.com".into(),
        state,
        package: package.into(),
        folder: String::new(),
        error: error.map(str::to_string),
        found_on: None,
        video: None,
        best_height: 0,
    }
}

fn steps(ids: &[i64]) -> VecDeque<Step> {
    let mut all = vec![];
    let mut add = |name: &str, messages: Vec<Message>| all.push(Step(name.into(), messages, true));
    let row = |i: usize| Message::RowPressed(ids[i]);

    add("01-list", vec![]);
    add("02-list-selected", vec![row(0)]);
    for (name, tab) in [("peers", DetailsTab::Peers), ("sources", DetailsTab::HttpSources), ("speed", DetailsTab::Speed)] {
        add(&format!("03-details-{name}"), vec![Message::SetDetailsTab(tab)]);
    }
    let torrent = ids.len() - 1;
    for (name, tab) in [("general", DetailsTab::General), ("trackers", DetailsTab::Trackers), ("peers", DetailsTab::Peers), ("content", DetailsTab::Content)] {
        add(&format!("04-torrent-{name}"), vec![row(torrent), Message::SetDetailsTab(tab)]);
    }
    for kind in MenuKind::ALL {
        add(&format!("05-menu-{kind:?}"), vec![Message::CloseMenus, Message::OpenMenu(kind)]);
    }
    add("06-context-menu", vec![Message::CloseMenus, Message::CursorMoved(iced::Point::new(500.0, 300.0)), Message::RowRightPressed(ids[1])]);
    add("07-options-general", vec![Message::CloseMenus, Message::OpenOptions]);
    for tab in [
        OptionsTab::Connection,
        OptionsTab::Proxy,
        OptionsTab::Logins,
        OptionsTab::Scheduler,
        OptionsTab::Rss,
        OptionsTab::WebUi,
        OptionsTab::LinkRules,
        OptionsTab::Advanced,
        OptionsTab::Files,
        OptionsTab::Notifications,
        OptionsTab::Torrent,
        OptionsTab::Appearance,
    ] {
        add(&format!("08-options-{tab:?}"), vec![Message::SetOptionsTab(tab)]);
    }
    let dialog = |m: Message| vec![Message::CloseDialog, m];
    add("10-plugins", dialog(Message::OpenPlugins));
    add("11-browser-extension", dialog(Message::OpenExtension));
    add("12-search-plugins", vec![Message::CloseDialog, Message::SetMainTab(MainTab::Search), Message::SearchTogglePlugins]);
    add("13-add-search-plugin", vec![Message::OpenAddPlugin]);
    let hit = |title: &str| SearchResult {
        title: title.into(),
        link: "magnet:?xt=urn:btih:0".into(),
        size: 734_003_200,
        seeders: 1200,
        leechers: 34,
        source: "Internet Archive".into(),
        page: "https://example.com".into(),
        published: "2026-01-31".into(),
    };
    let long = "A very long title that goes on and on, with (2026) [Many] {Brackets} and-no-spaces-in-this-part-at-all-to-wrap-on";
    add("14-search", vec![Message::CloseDialog, Message::SearchDone(vec![hit("Short title"), hit(long)], vec!["Jackett: needs an API key".into()])]);
    add("15-link-grabber-empty", vec![Message::SetMainTab(MainTab::LinkGrabber)]);
    add(
        "16-link-grabber",
        vec![Message::LgChecked(vec![
            grabbed("Holiday.part1.rar", Some(1_073_741_824), "Holiday", LinkState::Online, None),
            grabbed("Holiday.part2.rar", Some(1_073_741_824), "Holiday", LinkState::Online, None),
            grabbed("clip.mp4", Some(52_428_800), "clip", LinkState::Online, None),
            grabbed("video.mp4", None, "video", LinkState::Offline, Some("yt-dlp isn't installed. Get it to download from this site.")),
            grabbed("a-long-file-name-without-any-spaces-that-has-to-wrap-somewhere-in-this-row-2026-final-version.pdf", None, "docs", LinkState::Unknown, None),
            grabbed("cover.jpg", Some(90_000), "docs", LinkState::Online, None),
        ])],
    );
    let video = |name: &str, best_height: u32| GrabbedLink {
        url: format!("https://youtu.be/{name}"),
        video: Some(Default::default()),
        best_height,
        ..grabbed(&format!("{name}.mp4"), None, "A playlist", LinkState::Online, None)
    };
    let sound = idm_lib::constants::VideoChoice { format: idm_lib::constants::VideoFormat::AudioMp3, ..Default::default() };
    add("17-link-grabber-videos", vec![Message::LgClear, Message::LgChecked(vec![video("First video", 2160), video("Second video", 0), video("Only the sound", 1080)]), Message::LgVideo(2, sound)]);
    add("20-site-grabber", vec![Message::SetMainTab(MainTab::Downloads), Message::OpenGrabber]);
    add("21-statistics", dialog(Message::OpenStatistics));
    add("22-about", dialog(Message::OpenAbout));
    add("23-create-torrent", dialog(Message::OpenCreateTorrent));
    let on_row = |m: Message| vec![Message::CloseDialog, Message::RowPressed(ids[1]), m];
    add("24-tags", on_row(Message::OpenEditTags));
    add("25-category", on_row(Message::OpenCategory));
    add("26-remove", on_row(Message::RequestDeleteSelected));
    add("27-properties", on_row(Message::ShowProperties));
    add("28-rename", on_row(Message::OpenPrompt(PromptKind::Rename)));
    add("29-speed-limit", on_row(Message::OpenPrompt(PromptKind::SpeedLimit)));
    add("30-remote", dialog(Message::OpenRemote));
    add("31-properties-running", vec![Message::CloseDialog, row(0), Message::ShowProperties]);
    add("32-properties-torrent", vec![Message::CloseDialog, row(torrent), Message::ShowProperties]);
    // These read the clipboard, so their tasks are dropped.
    all.push(Step("33-add-url".into(), vec![Message::CloseDialog, Message::OpenAddDialog, Message::AddUrlChanged("https://files.example.com/setup.exe".into())], false));
    all.push(Step("34-batch".into(), vec![Message::CloseDialog, Message::OpenBatchDialog], false));
    all.into()
}

fn main() -> iced::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |i: usize, default: &str| args.get(i).cloned().unwrap_or_else(|| default.into());
    let folder = PathBuf::from(args.first().expect("the folder for the pictures"));
    let data = folder.join("data");
    std::fs::create_dir_all(&data).expect("the pictures folder");
    std::env::set_var("APPDATA", &data);

    let prefs = UiPrefs {
        theme: if arg(1, "light") == "dark" { ThemeMode::Dark } else { ThemeMode::Classic },
        language: arg(2, "en"),
        ui_scale: arg(5, "1").parse().unwrap_or(1.0),
        monitor_clipboard: false,
        check_updates: false,
        close_to_tray: false,
        show_progress_on_start: false,
        show_complete_dialog: false,
        show_site_icons: false,
        ..Default::default()
    };
    prefs.save();
    let size = iced::Size::new(arg(3, "1000").parse().unwrap_or(1000.0), arg(4, "620").parse().unwrap_or(620.0));

    let runtime = idm_lib::services::get_runtime();
    let _guard = runtime.enter();
    let mut db = idm_lib::utils::connect_default_sqlite().expect("the test list");
    idm_lib::model::database::init_schema(&mut db).expect("the test list's tables");
    let queue = QueueServiceImpl::new(Arc::new(std::sync::Mutex::new(db)), idm_lib::config::Config::load().get());
    let site = server();
    let mut ids = vec![];
    for (path, name, start) in [
        ("slow", "Ubuntu desktop.iso", true),
        ("small", "Report.pdf", true),
        ("missing", "Gone.zip", true),
        ("later", "a-very-long-file-name-that-does-not-fit-in-its-column-at-any-reasonable-window-width-2026.tar.gz", false),
        ("magnet", "", false),
    ] {
        let url = if path == "magnet" { "magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Test+torrent".into() } else { format!("{site}/{path}") };
        let name = (!name.is_empty()).then(|| name.to_string());
        let id = runtime.block_on(queue.add_download_with(&url, Some(folder.join("files")), name, start, RequestDetails::default()));
        ids.push(id.expect("added"));
    }
    runtime.block_on(tokio::time::sleep(Duration::from_secs(2)));

    iced::application("RIDE screens", Walk::update, Walk::view)
        .theme(|w| w.app.theme())
        .default_font(idm_lib::ui::app::ui_default_font())
        .scale_factor(|w| w.app.scale_factor())
        .subscription(|w| w.app.subscription().map(Event::App))
        .window(window::Settings { size, position: window::Position::Specific(iced::Point::new(-6000.0, -6000.0)), ..Default::default() })
        .run_with(move || {
            let (app, start) = IcedApp::new(queue);
            let walk = Walk { app, steps: steps(&ids), window: None, folder, size };
            (walk, Task::batch([start.map(Event::App), window::get_latest().and_then(|id| Task::done(Event::Window(id)))]))
        })
}
