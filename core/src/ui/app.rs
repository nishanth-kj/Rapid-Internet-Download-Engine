//! Main window state and message handling. Rendering lives in `view.rs` and `dialogs.rs`.

use crate::constants::{Browser, HelperTool};
use crate::config::{Config, Settings};
use crate::services::{SecretServiceImpl, SecretServiceTrait};
use crate::services::{PlatformServiceImpl, PlatformServiceTrait, WebUiServiceImpl, WebUiServiceTrait};
use crate::config::system::{
    MAX_CONCURRENT_DOWNLOADS, MAX_RETRIES_LIMIT, MAX_SEGMENTS, MIN_CONCURRENT_DOWNLOADS, MIN_RETRIES, MIN_SEGMENTS,
};
use crate::model::{DownloadId, DownloadStatus};
use crate::services::{BrowserExtensionServiceImpl, BrowserExtensionServiceTrait, DownloadSnapshot};
use crate::services::QueueServiceImpl;
use crate::ui::format::{self, FileCategory};
use crate::ui::prefs::{Column, UiPrefs};
use crate::ui::theme::{Accent, Palette, ThemeMode};
use crate::ui::torrent_ui::{CreateTorrentForm, FilePriority, PieceSize, TorrentDraft, TorrentOpt, TorrentTab};
use crate::services::TorrentDetails;
use crate::ui::tray::{Tray, TrayAction};
use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::widget::{text_editor, text_input};
use iced::{event, mouse, window, Event, Point, Subscription, Task, Theme};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DOUBLE_CLICK: Duration = Duration::from_millis(450);

/// Left-hand tree selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Filter {
    All,
    Category(FileCategory),
    Unfinished,
    Finished,
    Downloading,
    Queued,
    Paused,
    Failed,
    Torrents,
    /// Torrents: finished and sharing.
    Seeding,
}

impl Filter {
    pub fn matches(self, d: &DownloadSnapshot) -> bool {
        match self {
            Filter::All => true,
            Filter::Category(c) => FileCategory::from_filename(&d.filename) == c,
            Filter::Unfinished => d.status != DownloadStatus::Completed,
            Filter::Finished => d.status == DownloadStatus::Completed,
            Filter::Downloading => d.status == DownloadStatus::Downloading,
            Filter::Queued => d.status == DownloadStatus::Queued,
            Filter::Paused => d.status == DownloadStatus::Paused,
            Filter::Failed => d.status == DownloadStatus::Error,
            Filter::Torrents => d.is_torrent,
            Filter::Seeding => d.is_torrent && d.status == DownloadStatus::Completed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuKind {
    Tasks,
    File,
    Downloads,
    Torrent,
    View,
    Help,
}

impl MenuKind {
    pub const ALL: [MenuKind; 6] = [MenuKind::Tasks, MenuKind::File, MenuKind::Downloads, MenuKind::Torrent, MenuKind::View, MenuKind::Help];

    pub fn label(self) -> &'static str {
        match self {
            MenuKind::Tasks => "Tasks",
            MenuKind::File => "File",
            MenuKind::Downloads => "Downloads",
            MenuKind::Torrent => "Torrent",
            MenuKind::View => "View",
            MenuKind::Help => "Help",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailsTab {
    General,
    /// Torrents only
    Trackers,
    /// Peers for torrents, connections for files.
    Peers,
    HttpSources,
    /// Torrents only: the files inside.
    Content,
    Speed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptionsTab {
    General,
    Connection,
    Proxy,
    Logins,
    Scheduler,
    Rss,
    WebUi,
    LinkRules,
    Advanced,
    Files,
    Notifications,
    Torrent,
    Appearance,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Dialog {
    AddUrl,
    Batch,
    Options,
    ConfirmDelete(Vec<DownloadId>),
    Properties(DownloadId),
    Complete(DownloadId),
    TorrentDetails(DownloadId),
    CreateTorrent,
    About,
    Statistics,
    /// Tags for the selected downloads.
    EditTags(Vec<DownloadId>),
    /// Torrent category for the selected downloads.
    Category(Vec<DownloadId>),
    /// Everything that can be added to the app: browser extensions, search plugins, helper programs.
    Plugins,
    /// Adding the browser extension, step by step.
    BrowserExtension,
    /// Installed search plugins (table, Install a new one, Check for updates).
    SearchPlugins,
    /// Plugin source: local file or web link.
    AddSearchPlugin,
    /// Rename a download / change its address.
    Prompt(PromptKind, DownloadId),
    /// Quit while files are downloading?
    ConfirmExit,
    /// Read-only text (archive contents).
    TextView(String, String),
    Grabber,
}

/// The site grabber window.
#[derive(Debug)]
pub struct GrabberState {
    pub url: String,
    pub depth: u32,
    pub extensions: String,
    pub busy: bool,
    pub error: Option<String>,
    /// (file link, ticked)
    pub found: Vec<(String, bool)>,
    pub scanned: bool,
}

impl Default for GrabberState {
    fn default() -> Self {
        Self {
            url: String::new(),
            depth: 1,
            extensions: "zip rar 7z pdf mp3 mp4 mkv iso exe msi jpg png".into(),
            busy: false,
            error: None,
            found: Vec::new(),
            scanned: false,
        }
    }
}

/// The UI font: the system default, or one covering the chosen language's script. Fonts
/// are loaded at start (see `IcedApp::new`).
pub fn ui_default_font() -> iced::Font {
    let lang = UiPrefs::load().language;
    match crate::ui::i18n::script_of(&lang) {
        None => iced::Font::DEFAULT,
        Some(script) => iced::Font::with_name(PlatformServiceImpl.script_font_family(script)),
    }
}

/// Actions that can have a Ctrl + letter shortcut: (id, label, default letter).
pub const SHORTCUT_ACTIONS: [(&str, &str, &str); 8] = [
    ("add", "Add new download", "n"),
    ("batch", "Add batch download", "b"),
    ("grabber", "Link grabber", "l"),
    ("find", "Find", "f"),
    ("options", "Options", "o"),
    ("pause", "Pause", "p"),
    ("resume", "Resume", "r"),
    ("select_all", "Select all", "a"),
];

/// On/off settings edited on Options › Advanced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingToggle {
    KeepServerDate,
    AutoStartOnLaunch,
    RemoveWhenFinished,
    SilentMode,
    DeepExtraction,
    DeleteInfoFiles,
    NotifyAdded,
    NotifyFinished,
    NotifyFailed,
    ConfirmExit,
    SplitByHost,
    SearchPasswords,
    ExtractLowPriority,
    DebugLog,
    AutoReconnect,
    AskArchivePassword,
    SilentWhenHidden,
}

/// Numbers edited on Options › Advanced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberSetting {
    MinBattery,
    BackupMinutes,
    ConnectTimeout,
    ReadTimeout,
    VideoMaxHeight,
    LogDays,
    ExtraBelowKbps,
    ExtraDownloads,
    Mp3Bitrate,
}

/// What a one-line prompt dialog changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    Rename,
    EditAddress,
    Comment,
    ArchivePassword,
    RemoteAddress,
    SpeedLimit,
}

/// What the main area shows (tabs above the list).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MainTab {
    #[default]
    Downloads,
    LinkGrabber,
    Search,
}

/// The Link Grabber window: links waiting to be checked and added.
#[derive(Debug, Default)]
pub struct LinkGrabberState {
    pub input: text_editor::Content,
    pub rows: Vec<(crate::services::GrabbedLink, bool)>,
    /// Show, tick and download only files of this type; None = every type.
    pub only: Option<FileCategory>,
    pub busy: bool,
    pub folder: String,
    pub error: Option<String>,
    /// Auto-confirm: when the checked links start by themselves.
    pub auto_confirm_at: Option<std::time::Instant>,
}

impl LinkGrabberState {
    pub fn shows(&self, link: &crate::services::GrabbedLink) -> bool {
        self.only.is_none_or(|c| link.category() == c)
    }

    /// How many ticked files the current type filter shows: what Start downloads.
    pub fn picked(&self) -> usize {
        self.rows.iter().filter(|(l, on)| *on && self.shows(l)).count()
    }

    /// The file types found, with how many of each.
    pub fn types(&self) -> Vec<(FileCategory, usize)> {
        FileCategory::ALL
            .into_iter()
            .map(|c| (c, self.rows.iter().filter(|(l, _)| l.category() == c).count()))
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    pub fn tick_shown(&mut self, on: bool) {
        let only = self.only;
        for (l, ticked) in &mut self.rows {
            if only.is_none_or(|c| l.category() == c) {
                *ticked = on;
            }
        }
    }

    /// A video saved as sound changes type: show everything when the chosen type is now empty.
    pub fn keep_type_filter(&mut self) {
        if !self.rows.iter().any(|(l, _)| self.shows(l)) {
            self.only = None;
        }
    }

    /// Takes the ticked files that are shown off the list.
    pub fn take_picked(&mut self) -> Vec<crate::services::GrabbedLink> {
        let (taken, left): (Vec<_>, Vec<_>) = std::mem::take(&mut self.rows).into_iter().partition(|(l, on)| *on && self.shows(l));
        self.rows = left;
        if !self.rows.iter().any(|(l, _)| self.shows(l)) {
            self.only = None;
        }
        taken.into_iter().map(|(l, _)| l).collect()
    }
}

/// The "Add to your browser" window.
#[derive(Debug, Default)]
pub struct ExtensionState {
    /// Browsers on this computer and their programs; None while looking.
    pub found: Option<Vec<(Browser, std::path::PathBuf)>>,
    /// The browser being set up, and the folder with the extension.
    pub chosen: Option<(Browser, std::path::PathBuf)>,
    pub error: Option<String>,
    /// The helper programs on this computer; None while looking.
    pub tools: Option<HashSet<HelperTool>>,
    /// The ones being downloaded now.
    pub getting: HashSet<HelperTool>,
}

/// The torrent search window.
#[derive(Debug, Default)]
pub struct SearchState {
    pub query: String,
    pub results: Vec<crate::services::SearchResult>,
    pub errors: Vec<String>,
    pub busy: bool,
    /// A search has run (so "no results" can be shown).
    pub searched: bool,
    /// Plugin source window: the web link box is showing.
    pub show_link_input: bool,
    pub category: crate::constants::SearchCategory,
    /// "All plugins" or one plugin's name.
    pub plugin_choice: String,
    /// Add plugin dialog: address being typed, and a message about the last attempt.
    /// Plugins in the repository's list that this version doesn't carry itself.
    pub listed: Vec<crate::services::CatalogPlugin>,
    pub plugin_url: String,
    pub plugin_note: Option<String>,
    /// Result filters: text in the name, minimum seeds, size range in MB.
    pub filter: String,
    pub min_seeds: String,
    pub min_mb: String,
    pub max_mb: String,
}

/// Per-row facts the engine snapshot doesn't carry, tracked while the app runs.
#[derive(Debug, Clone, Copy)]
pub struct RowMeta {
    pub added_at: i64,
    pub last_try_at: Option<i64>,
    pub last_status: DownloadStatus,
}

#[derive(Debug, Clone, Default)]
pub struct AddForm {
    pub url: String,
    pub filename: String,
    pub filename_edited: bool,
    pub folder: String,
    pub folder_edited: bool,
    pub start_now: bool,
    pub category_subfolder: bool,
    /// Category picked by hand; None means "detect from the file name".
    pub category: Option<FileCategory>,
    /// Optional expected checksum (MD5, SHA-1 or SHA-256).
    pub checksum: String,
    /// Other addresses for the same file, separated by spaces, commas or new lines.
    pub mirrors: String,
    /// The web page the link came from (sent as the Referer; some sites need it).
    pub referer: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct OptionsDraft {
    pub download_dir: String,
    pub max_concurrent: String,
    pub max_segments: String,
    pub max_retries: String,
    pub speed_limit: String,
    pub speed_mode: crate::constants::SpeedMode,
    pub if_file_exists: crate::constants::FileExistsAction,
    pub add_date_to_names: bool,
    pub user_agent: String,
    pub proxy_mode: crate::constants::ProxyMode,
    pub proxy_host: String,
    pub proxy_port: String,
    pub proxy_user: String,
    /// Typed only to change it; the saved one stays in the keychain.
    pub proxy_password: String,
    pub proxy_bypass: String,
    /// (site, user, new password typed now — empty keeps the saved one)
    pub logins: Vec<(String, String, String)>,
    pub removed_logins: Vec<String>,
    pub login_site: String,
    pub login_user: String,
    pub login_pass: String,
    pub scheduler: crate::config::SchedulerSettings,
    pub rss: crate::config::RssSettings,
    pub rss_refresh: String,
    pub rss_new_url: String,
    pub rss_new_contains: String,
    pub rss_new_not: String,
    pub web_ui: crate::config::WebUiSettings,
    pub web_port: String,
    /// Typed now; empty keeps the saved password.
    pub web_password: String,
    /// (category label, folder); empty folder = the default download folder.
    pub category_folders: Vec<(&'static str, String)>,
    pub move_finished_to: String,
    pub run_on_finish: String,
    pub keep_streams_as_ts: bool,
    pub run_on_finish_args: String,
    pub remove_after_days: String,
    pub sounds: crate::config::SoundSettings,
    pub antivirus: crate::config::AntivirusSettings,
    pub quota_enabled: bool,
    pub quota_mb: String,
    pub quota_hours: String,
    /// (server pattern, max connections) as typed.
    pub server_limits: Vec<(String, String)>,
    pub limit_pattern: String,
    pub limit_max: String,
    pub theme: ThemeMode,
    pub accent: Accent,
    pub category_subfolders: bool,
    pub show_progress_on_start: bool,
    pub open_folder_when_done: bool,
    pub confirm_remove: bool,
    pub start_with_windows: bool,
    pub close_to_tray: bool,
    pub start_minimized: bool,
    pub check_updates: bool,
    pub show_complete_dialog: bool,
    pub monitor_clipboard: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Message {
    Tick,
    SnapshotReceived(DownloadSnapshot),
    CursorMoved(Point),
    /// The window's size without the zoom, and its size in zoomed units (one of them).
    WindowOpened(iced::Size),
    WindowResized(iced::Size),
    /// The download list was scrolled sideways: its header follows.
    ListScrolled(f32),
    ModifiersChanged(Modifiers),
    KeyPressed(Key, Modifiers),

    SelectFilter(Filter),
    ToggleAllExpanded,
    SearchChanged(String),
    FocusSearch,
    RowPressed(DownloadId),
    SelectAll,
    RowRightPressed(DownloadId),
    SortBy(Column),

    OpenMenu(MenuKind),
    CloseMenus,

    ResumeSelected,
    PauseSelected,
    ResumeAll,
    PauseAll,
    RequestDeleteSelected,
    RequestDeleteCompleted,
    DeleteWithFile(bool),
    ConfirmDelete,
    OpenFile,
    OpenFolder,
    CopyUrls,
    OpenSearch,
    OpenCategory,
    SetCategory(Option<String>),
    CatName(String),
    CatFolder(String),
    CatMove(bool),
    CatAdd,
    CatRemove(String),
    SelectCategory(String),
    OpenGrabber,
    OpenLinkGrabber,
    SetMainTab(MainTab),
    LgAction(text_editor::Action),
    LgCheck,
    LgChecked(Vec<crate::services::GrabbedLink>),
    LgToggle(usize, bool),
    LgAll(bool),
    LgOnly(Option<FileCategory>),
    LgFolder(String),
    /// Format and quality for one video.
    LgVideo(usize, crate::constants::VideoChoice),
    /// The choice of this row for every video in the list.
    LgVideoAll(usize),
    LgAdd(bool),
    LgImport,
    LgImported(Option<String>),
    LgClear,
    RulePattern(String),
    RuleFolder(String),
    RuleAdd,
    RuleRemove(usize),
    FilterInput(String),
    FilterAdd,
    FilterRemove(usize),
    PasswordInput(String),
    PasswordAdd,
    PasswordRemove(usize),
    ExtractEnabled(bool),
    ExtractDelete(bool),
    ExtractSubfolder(bool),
    SevenZipPath(String),
    ClickNLoad(bool),
    PreventSleep(bool),
    ReconnectCommand(String),
    ReconnectNow,
    StopAfterThis,
    SkipSelected(bool),
    ForceStartSelected,
    OpenPrompt(PromptKind),
    PromptInput(String),
    PromptOk,
    OpenAddressInBrowser,
    ExtractNow,
    Extracted(Result<String, String>),
    LgCancelAutoConfirm,
    RuleFrom(String),
    RuleTo(String),
    RewriteAdd,
    RewriteRemove(usize),
    NameRuleAdd,
    NameRuleRemove(usize),
    SkipInput(String),
    SkipAdd,
    SkipRemove(usize),
    SetAutoConfirm(String),
    SetPerHost(String),
    SetMinFree(String),
    SetFfmpegPath(String),
    ExtractFolder(String),
    ToggleSetting(SettingToggle, bool),
    SetNumber(NumberSetting, String),
    SetIpVersion(crate::constants::IpVersion),
    SetVideoFormat(crate::constants::VideoFormat),
    SetExtractExists(crate::constants::ExtractExists),
    MoveSelected(crate::constants::MoveTo),
    ResetSelected,
    RemoveMissingFiles,
    BackupNow,
    ExitNow,
    ShowArchiveContents,
    ArchiveListed(Result<(String, String), String>),
    ConvertMp3,
    Converted(Result<String, String>),
    CheckNewer,
    CheckedNewer(Result<String, String>),
    CreatePortable,
    PortableCreated(Option<Result<String, String>>),
    Zoom(i32),
    GrabSaveOffline,
    GrabOfflineSaved(Option<Result<String, String>>),
    AbortExtraction,
    TestArchive,
    ArchiveTested(Result<String, String>),
    SetRowHeight(String),
    SetUpdateHours(String),
    UpdateTick,
    SetSubtitles(String),
    SetSubPath(String),
    DeepSkipInput(String),
    DeepSkipAdd,
    DeepSkipRemove(usize),
    SiteCookies(String),
    ToggleExtract(u8, bool),
    FontLoaded,
    LoadIcons,
    IconLoaded(String, Option<Vec<u8>>),
    ToggleSiteIcons,
    SetPacUrl(String),
    SetShortcut(&'static str, String),
    SetHiddenMenu(String),
    SetLanguage(String),
    ExportLanguageTemplate,
    OpenRemote,
    SiteFrom(String),
    SiteUa(String),
    SiteProxy(String),
    SiteRuleAdd,
    SiteRuleRemove(usize),
    CrawlFrom(String),
    CrawlTypes(String),
    CrawlActionPicked(crate::constants::CrawlAction),
    CrawlRuleAdd,
    CrawlRuleRemove(usize),
    RuleHost(String),
    RuleRename(String),
    FindRouter,
    RouterFound(Result<String, String>),
    GrabSaveProject,
    ProjectRemove(usize),
    BatchPrefix(String),
    BatchSuffix(String),
    BatchNumbered(bool),
    BatchKeepName(bool),
    GrabUrl(String),
    GrabDepth(u32),
    GrabExtensions(String),
    RunGrab,
    GrabDone(Result<Vec<String>, String>),
    GrabToggle(usize, bool),
    GrabAll(bool),
    GrabDownload,
    Preview,
    SearchQuery(String),
    RunSearch,
    SearchDone(Vec<crate::services::SearchResult>, Vec<String>),
    SearchDownload(usize),
    SearchAdded(Result<String, String>),
    SearchTogglePlugins,
    PluginShowLink,
    SearchFilter(String),
    SearchMinSeeds(String),
    SearchMinMb(String),
    SearchMaxMb(String),
    SearchOpenPage(usize),
    SearchCopyLink(usize),
    PluginsCheckUpdates,
    PluginsUpdated(Vec<String>, Vec<String>),
    SearchCategoryPicked(crate::constants::SearchCategory),
    SearchPluginPicked(String),
    OpenAddPlugin,
    PluginSetting(String, String, String),
    PluginUrl(String),
    PluginInstallUrl,
    PluginInstallFile,
    /// One of the plugins that come with the app (index into READY_PLUGINS).
    PluginInstallReady(usize),
    /// The plugin list from the repository.
    PluginCatalog(Result<Vec<crate::services::CatalogPlugin>, String>),
    /// One of the plugins that only the repository's list has.
    PluginInstallListed(usize),
    PluginInstalled(Result<String, String>),
    PluginRemove(String),
    PluginEnabled(String, bool),
    BanPeer(String),
    UnbanPeer(String),
    OpenEditTags,
    TagsInput(String),
    SaveTags,
    SelectTag(String),
    ShowProperties,
    PauseOne(DownloadId),
    ResumeOne(DownloadId),
    RemoveOne(DownloadId),

    ToggleColumn(Column),
    ToggleCategories,
    ToggleDetails,
    SetTheme(ThemeMode),
    SetDetailsTab(DetailsTab),

    OpenAddDialog,
    ClipboardForAdd(Option<String>),
    PasteIntoAdd,
    AddUrlChanged(String),
    AddChecksum(String),
    AddMirrors(String),
    AddReferer(String),
    ShowSha256(DownloadId),
    Sha256Ready(DownloadId, Result<String, String>),
    AddFilenameChanged(String),
    AddFolderChanged(String),
    AddStartNow(bool),
    AddCategorySubfolder(bool),
    AddCategoryPicked(FileCategory),
    SubmitAdd,
    AddLater,
    ToggleProgressDetails,
    DeleteDontAsk(bool),
    CompleteDontShow(bool),
    ClipboardPoll(Option<String>),

    OpenBatchDialog,
    BatchFromClipboard,
    ClipboardForBatch(Option<String>),
    BatchAction(text_editor::Action),
    BatchStartNow(bool),
    SubmitBatch,

    OpenOptions,
    OpenAppearance,
    SetOptionsTab(OptionsTab),
    OptDownloadDir(String),
    OptConcurrent(String),
    OptSegments(String),
    OptRetries(String),
    OptSpeedLimit(String),
    OptSpeedMode(crate::constants::SpeedMode),
    OptUserAgent(String),
    SchedEnabled(bool),
    RssEnabled(bool),
    WebEnabled(bool),
    WebAllowLan(bool),
    WebPort(String),
    WebUser(String),
    WebPassword(String),
    OpenWebUi,
    RssRefresh(String),
    RssNewUrl(String),
    RssNewContains(String),
    RssNewNot(String),
    RssAdd,
    RssRemove(usize),
    RssCheckNow,
    OptCategoryFolder(usize, String),
    OptMoveFinishedTo(String),
    OptRunOnFinish(String),
    OptKeepTs(bool),
    OptRunOnFinishArgs(String),
    OpenStatistics,
    ExportList,
    ExportListTo(Option<std::path::PathBuf>),
    ImportList,
    ImportListFrom(Option<std::path::PathBuf>),
    ExportSettings,
    ExportSettingsTo(Option<std::path::PathBuf>),
    ImportSettings,
    ImportSettingsFrom(Option<std::path::PathBuf>),
    OptRemoveAfterDays(String),
    OptSoundsEnabled(bool),
    /// 0 = finished, 1 = failed, 2 = all done
    OptSoundFile(u8, String),
    TestSound(u8),
    OptAvEnabled(bool),
    OptAvProgram(String),
    OptAvArgs(String),
    OptQuotaEnabled(bool),
    OptQuotaMb(String),
    OptQuotaHours(String),
    LimitPattern(String),
    LimitMax(String),
    LimitAdd,
    LimitRemove(usize),
    SchedStart(String),
    SchedStop(String),
    SchedDay(usize, bool),
    SchedWhenDone(crate::constants::WhenDone),
    SchedSpeedEnabled(bool),
    SchedSpeedFrom(String),
    SchedSpeedTo(String),
    SchedSpeedDay(usize, bool),
    SchedSpeedMode(crate::constants::SpeedMode),
    OpenScheduler,
    AddTorrentFile,
    TorrentLimitDl(String),
    TorrentLimitUl(String),
    TorrentApplyLimits(DownloadId),
    TorrentForceStart(DownloadId),
    TorrentSuperSeeding(DownloadId, bool),
    TorrentFirstLast(DownloadId, bool),
    TorrentMoveTo(String),
    TorrentMove(DownloadId),
    TorrentPeerInput(String),
    TorrentConnectPeer,
    ToggleTorrentDropdown,
    OpenAddMagnet,
    TorrentFilePicked(Option<std::path::PathBuf>),
    /// Result of adding a picked .torrent file: its name, or why it wasn't added.
    TorrentFileAdded(Result<String, String>),
    OptProxyMode(crate::constants::ProxyMode),
    OptProxyHost(String),
    OptProxyPort(String),
    OptProxyUser(String),
    OptProxyPassword(String),
    OptProxyBypass(String),
    LoginSite(String),
    LoginUser(String),
    LoginPass(String),
    LoginAdd,
    LoginRemove(usize),
    OptFileExists(crate::constants::FileExistsAction),
    OptAddDate(bool),
    SetSpeedMode(crate::constants::SpeedMode),
    SetPriority(crate::constants::Priority),
    OptTheme(ThemeMode),
    OptAccent(Accent),
    SetAccent(Accent),
    OptCategorySubfolders(bool),
    OptShowProgress(bool),
    OptOpenFolderDone(bool),
    OptConfirmRemove(bool),
    OptStartWithWindows(bool),
    OptCloseToTray(bool),
    OptStartMinimized(bool),
    WindowCloseRequested(window::Id),
    ShowWindow,
    OptShowComplete(bool),
    OptMonitorClipboard(bool),
    SaveOptions,

    OpenAbout,
    /// (asked by the user, result)
    CheckUpdates,
    /// Help › Add to your browser: the window, the browsers found, the one picked.
    OpenExtension,
    /// Help › Plugins: the window, what is installed, and "Install all".
    OpenPlugins,
    ToolsFound(HashSet<HelperTool>),
    GetTool(HelperTool),
    GotTool(HelperTool, Result<String, String>),
    InstallAllPlugins,
    ExtensionBrowsers(Vec<(Browser, std::path::PathBuf)>),
    ExtensionFor(Browser),
    CopyText(String),
    ShowFolder(std::path::PathBuf),
    UpdateChecked(bool, Result<Option<crate::services::ReleaseInfo>, String>),
    OpenUpdatePage,
    OptCheckUpdates(bool),
    // torrents
    OpenTorrentDetails(DownloadId, TorrentTab),
    TorrentTab(TorrentTab),
    TorrentFilePriority(i32, FilePriority),
    TorrentAllFiles(bool),
    TorrentSequential(DownloadId, bool),
    TorrentRecheck(DownloadId),
    TorrentReannounce(DownloadId),
    TrackerInput(String),
    TrackerAdd,
    OpenCreateTorrent,
    CtSource(String),
    CtOutput(String),
    CtTrackers(text_editor::Action),
    CtWebSeeds(String),
    CtComment(String),
    CtPiece(PieceSize),
    CtPrivate(bool),
    CtSeed(bool),
    CtSubmit,
    CtDone(Result<String, String>),
    OptTorrent(TorrentOpt),
    OpenTorrentSettings,
    CloseDialog,
    Exit,
}

pub struct IcedApp {
    pub(super) queue_manager: Arc<QueueServiceImpl>,
    pub(super) downloads: Vec<DownloadSnapshot>,
    pub(super) meta: HashMap<DownloadId, RowMeta>,
    pub(super) filter: Filter,
    pub(super) all_expanded: bool,
    pub(super) search: String,
    pub(super) selected: Vec<DownloadId>,
    pub(super) anchor: Option<DownloadId>,
    pub(super) last_click: Option<(DownloadId, Instant)>,
    pub(super) prefs: UiPrefs,
    pub(super) palette: Palette,
    pub(super) settings: Settings,
    pub(super) dialog: Option<Dialog>,
    pub(super) menu: Option<MenuKind>,
    pub(super) context_menu: Option<Point>,
    pub(super) cursor: Point,
    /// Size of the window before zooming; see `room`.
    pub(super) window: iced::Size,
    pub(super) modifiers: Modifiers,
    pub(super) details_tab: DetailsTab,
    pub(super) add: AddForm,
    pub(super) batch: text_editor::Content,
    pub(super) batch_start_now: bool,
    pub(super) options_tab: OptionsTab,
    pub(super) options: OptionsDraft,
    pub(super) delete_with_file: bool,
    pub(super) status_note: Option<String>,
    /// The look actually painted (System resolved to Classic or Dark).
    pub(super) resolved_theme: ThemeMode,
    /// False while loading the initial list, so old downloads don't pop up windows.
    started: bool,
    ticks: u32,
    pub(super) iced_theme: Theme,
    title_bar_dark: Option<bool>,
    pub(super) delete_dont_ask: bool,
    pub(super) complete_dont_show: bool,
    last_clip: Option<String>,
    clip_baseline: bool,
    pub(super) torrent_tab: TorrentTab,
    pub(super) torrent_view: Option<(DownloadId, TorrentDetails)>,
    /// Inputs in the torrent details window.
    pub(super) torrent_dl_limit: String,
    pub(super) torrent_ul_limit: String,
    pub(super) torrent_move_to: String,
    pub(super) torrent_peer: String,
    pub(super) tracker_input: String,
    pub(super) create_form: CreateTorrentForm,
    /// The ▾ menu next to the Torrent toolbar button is open.
    pub(super) torrent_dropdown: bool,
    pub(super) torrent_draft: TorrentDraft,
    /// Sidebar tag filter (applies on top of `filter`).
    pub(super) tag_filter: Option<String>,
    /// Sidebar torrent category filter.
    pub(super) category_filter: Option<String>,
    /// Speed tab: total and selected-item download speed, one sample a second.
    pub(super) speed_total: std::collections::VecDeque<f64>,
    pub(super) speed_selected: std::collections::VecDeque<f64>,
    pub(super) speed_selected_id: Option<DownloadId>,
    /// Category dialog: new category name and folder.
    pub(super) cat_name: String,
    pub(super) cat_folder: String,
    pub(super) cat_move: bool,
    /// Text of the Edit tags dialog.
    pub(super) tags_input: String,
    /// A newer published version, once found.
    pub(super) update: Option<crate::services::ReleaseInfo>,
    pub(super) extension: ExtensionState,
    pub(super) tsearch: SearchState,
    pub(super) grabber: GrabberState,
    pub(super) link_grabber: LinkGrabberState,
    pub(super) main_tab: MainTab,
    /// Options › Link grabber: new rule / filter / password being typed.
    pub(super) rule_pattern: String,
    pub(super) rule_folder: String,
    pub(super) filter_input: String,
    pub(super) password_input: String,
    /// Windows: the "keep awake" request is active.
    pub(super) awake_requested: bool,
    /// Text of the Rename / Edit address prompt.
    pub(super) prompt_input: String,
    /// Archive waiting for a password (Prompt › ArchivePassword).
    pub(super) password_archive: Option<PathBuf>,
    /// Options › Advanced: site / crawler rule being typed; packagizer host and rename.
    pub(super) site_from: String,
    pub(super) site_ua: String,
    pub(super) site_proxy: String,
    pub(super) site_cookies: String,
    pub(super) deep_skip_input: String,
    /// Last automatic update check (Instant), for the hourly timer.
    pub(super) last_update_check: std::time::Instant,
    pub(super) crawl_from: String,
    pub(super) crawl_types: String,
    pub(super) crawl_action: crate::constants::CrawlAction,
    pub(super) rule_host: String,
    pub(super) rule_rename: String,
    /// Site icons by host (None = the site has none); hosts already asked for.
    pub(super) site_icons: HashMap<String, Option<iced::widget::image::Handle>>,
    pub(super) icon_requests: std::collections::HashSet<String>,
    /// Batch download naming.
    pub(super) batch_prefix: String,
    pub(super) batch_suffix: String,
    pub(super) batch_numbered: bool,
    pub(super) batch_keep_name: bool,
    /// Options › Advanced: new rewrite / file-name rule and skip pattern being typed.
    pub(super) rule_from: String,
    pub(super) rule_to: String,
    pub(super) skip_input: String,
    tray: Option<Tray>,
    window_hidden: bool,
}

pub(super) fn search_input_id() -> text_input::Id {
    text_input::Id::new("main-search")
}

pub(super) fn list_header_id() -> iced::widget::scrollable::Id {
    iced::widget::scrollable::Id::new("list_header")
}

pub(super) fn add_url_input_id() -> text_input::Id {
    text_input::Id::new("add-url")
}

/// Finds the browsers on this computer.
fn find_tools_task(settings: &Settings, then: fn(HashSet<HelperTool>) -> Message) -> Task<Message> {
    let settings = settings.clone();
    Task::perform(
        async move {
            let find = move || HelperTool::ALL.into_iter().filter(|t| crate::services::has_tool(*t, &settings)).collect::<HashSet<_>>();
            tokio::task::spawn_blocking(find).await.unwrap_or_default()
        },
        then,
    )
}

fn find_browsers_task() -> Task<Message> {
    Task::perform(
        async {
            let find = || Browser::ALL.into_iter().filter_map(|b| Some((b, PlatformServiceImpl.browser_program(b)?))).collect();
            tokio::task::spawn_blocking(find).await.unwrap_or_default()
        },
        Message::ExtensionBrowsers,
    )
}

/// Looks for a newer release in the background; `asked` = the user chose Check for updates.
fn check_updates_task(asked: bool) -> Task<Message> {
    Task::perform(
        async { crate::services::UpdateServiceImpl.check().await.map_err(|e| e.to_string()) },
        move |r| Message::UpdateChecked(asked, r),
    )
}

/// Status note shown when a torrent action is used in a build without libtorrent.
pub(super) fn torrent_unavailable_note() -> String {
    crate::services::TorrentServiceImpl::unavailable_reason()
}

/// True for an error that Get yt-dlp solves.
pub(super) fn needs_yt_dlp(error: Option<&str>) -> bool {
    error.is_some_and(|e| e.contains("yt-dlp isn't installed"))
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

impl IcedApp {
    pub fn new(queue_manager: Arc<QueueServiceImpl>) -> (Self, Task<Message>) {
        let settings = Config::load().get();
        let prefs = UiPrefs::load();
        crate::ui::i18n::init(&prefs.language);
        crate::ui::view::set_row_height(prefs.row_height);
        let mut app = Self {
            queue_manager,
            downloads: Vec::new(),
            meta: HashMap::new(),
            filter: Filter::All,
            all_expanded: true,
            search: String::new(),
            selected: Vec::new(),
            anchor: None,
            last_click: None,
            palette: Palette::new(prefs.theme, prefs.accent),
            prefs,
            settings,
            dialog: None,
            menu: None,
            context_menu: None,
            cursor: Point::ORIGIN,
            window: iced::Size::new(1000.0, 620.0),
            modifiers: Modifiers::default(),
            details_tab: DetailsTab::General,
            add: AddForm::default(),
            batch: text_editor::Content::new(),
            batch_start_now: true,
            options_tab: OptionsTab::General,
            options: OptionsDraft::default(),
            delete_with_file: false,
            status_note: None,
            resolved_theme: ThemeMode::Classic,
            started: false,
            ticks: 0,
            iced_theme: Theme::Light,
            title_bar_dark: None,
            delete_dont_ask: false,
            complete_dont_show: false,
            last_clip: None,
            clip_baseline: false,
            torrent_tab: TorrentTab::General,
            torrent_view: None,
            torrent_dl_limit: String::new(),
            torrent_ul_limit: String::new(),
            torrent_move_to: String::new(),
            torrent_peer: String::new(),
            tracker_input: String::new(),
            create_form: CreateTorrentForm::default(),
            torrent_dropdown: false,
            torrent_draft: TorrentDraft::from_settings(crate::config::TorrentSettings::default()),
            tag_filter: None,
            category_filter: None,
            speed_total: std::collections::VecDeque::new(),
            speed_selected: std::collections::VecDeque::new(),
            speed_selected_id: None,
            cat_name: String::new(),
            cat_folder: String::new(),
            cat_move: true,
            tags_input: String::new(),
            update: None,
            extension: ExtensionState::default(),
            tsearch: SearchState::default(),
            grabber: GrabberState::default(),
            link_grabber: LinkGrabberState::default(),
            main_tab: MainTab::Downloads,
            rule_pattern: String::new(),
            rule_folder: String::new(),
            filter_input: String::new(),
            password_input: String::new(),
            awake_requested: false,
            prompt_input: String::new(),
            password_archive: None,
            site_from: String::new(),
            site_ua: String::new(),
            site_proxy: String::new(),
            site_cookies: String::new(),
            deep_skip_input: String::new(),
            last_update_check: std::time::Instant::now(),
            crawl_from: String::new(),
            crawl_types: String::new(),
            crawl_action: Default::default(),
            rule_host: String::new(),
            rule_rename: String::new(),
            site_icons: HashMap::new(),
            icon_requests: HashSet::new(),
            batch_prefix: String::new(),
            batch_suffix: String::new(),
            batch_numbered: false,
            batch_keep_name: true,
            rule_from: String::new(),
            rule_to: String::new(),
            skip_input: String::new(),
            tray: None,
            window_hidden: false,
        };
        app.apply_theme();
        let snaps = app.queue_manager.get_all_snapshots();
        app.ingest(snaps);
        app.started = true;
        crate::services::spawn(async { BrowserExtensionServiceImpl.refresh() });
        let dark = app.resolved_theme == ThemeMode::Dark;
        app.title_bar_dark = Some(dark);
        app.tray = Tray::new();
        tracing::info!("System tray icon: {}", if app.tray.is_some() { "ready" } else { "unavailable" });
        let mut startup = vec![sync_title_bar(dark)];
        // Translated UIs: load system fonts for their script (Devanagari, Arabic, CJK, etc.) so text isn't boxes.
        if let Some(script) = crate::ui::i18n::script_of(&app.prefs.language) {
            for f in PlatformServiceImpl.script_fonts(script) {
                if let Ok(bytes) = std::fs::read(&f) {
                    startup.push(iced::font::load(bytes).map(|_| Message::FontLoaded));
                }
            }
        }
        if app.prefs.start_minimized && app.tray.is_some() {
            app.window_hidden = true;
            startup.push(set_window_hidden(true));
        }
        if app.prefs.check_updates {
            startup.push(check_updates_task(false));
        }
        (app, Task::batch(startup))
    }

    pub fn title(&self) -> String {
        let active: Vec<&DownloadSnapshot> =
            self.downloads.iter().filter(|d| d.status == DownloadStatus::Downloading).collect();
        if active.is_empty() {
            "RIDE".to_string()
        } else {
            let speed: f64 = active.iter().map(|d| d.speed_bytes_per_sec).sum();
            format!("RIDE — {} active, {}", active.len(), format::rate(speed).trim())
        }
    }

    pub fn theme(&self) -> Theme {
        self.iced_theme.clone()
    }

    // ---- data -------------------------------------------------------------------------

    /// Replaces the list with the engine's current view and updates per-row metadata.
    fn ingest(&mut self, snaps: Vec<DownloadSnapshot>) {
        let t = now();
        for s in &snaps {
            self.note_status(s, t);
        }
        self.meta.retain(|id, _| snaps.iter().any(|s| s.id == *id));
        self.selected.retain(|id| snaps.iter().any(|s| s.id == *id));
        self.downloads = snaps;
    }

    fn note_status(&mut self, s: &DownloadSnapshot, t: i64) {
        let is_new = !self.meta.contains_key(&s.id);
        let m = self.meta.entry(s.id).or_insert(RowMeta {
            added_at: t,
            last_try_at: None,
            last_status: s.status,
        });
        if s.status == DownloadStatus::Downloading && (m.last_status != DownloadStatus::Downloading || m.last_try_at.is_none()) {
            m.last_try_at = Some(t);
        }
        let just_finished = !is_new && m.last_status != DownloadStatus::Completed && s.status == DownloadStatus::Completed;
        let just_failed = !is_new && m.last_status != DownloadStatus::Error && s.status == DownloadStatus::Error;
        m.last_status = s.status;

        if !self.started {
            return;
        }
        let silent = self.settings.silent_mode || (self.settings.silent_when_hidden && self.window_hidden);
        if !silent {
            let cfg = &self.settings;
            let note = if is_new && cfg.notify_added {
                Some(("RIDE — Download added", s.filename.clone()))
            } else if just_finished && cfg.notify_finished {
                Some(("RIDE — Download finished", s.filename.clone()))
            } else if just_failed && cfg.notify_failed {
                Some(("RIDE — Download failed", s.filename.clone()))
            } else {
                None
            };
            if let Some((title, body)) = note {
                PlatformServiceImpl.notify(title, &body);
            }
        }
        if is_new && !silent && self.prefs.show_progress_on_start && self.dialog.is_none() {
            self.selected = vec![s.id];
            self.anchor = Some(s.id);
            self.dialog = Some(Dialog::Properties(s.id));
        }
        if !silent && self.settings.sounds.enabled && (just_finished || just_failed) {
            let busy = self
                .downloads
                .iter()
                .any(|d| d.id != s.id && matches!(d.status, DownloadStatus::Downloading | DownloadStatus::Queued));
            let snd = &self.settings.sounds;
            let file = if just_failed {
                &snd.on_error
            } else if !busy {
                &snd.on_all_done
            } else {
                &snd.on_complete
            };
            PlatformServiceImpl.play_sound(file);
        }
        if just_finished {
            self.status_note = Some(format!("Finished: {}", s.filename));
            let showing_this = matches!(self.dialog, Some(Dialog::Properties(id)) if id == s.id);
            if !silent && self.prefs.show_complete_dialog && (self.dialog.is_none() || showing_this) {
                self.complete_dont_show = false;
                self.dialog = Some(Dialog::Complete(s.id));
            }
            if self.prefs.open_folder_when_done {
                open_path(&s.destination, true);
            }
            if self.settings.remove_when_finished {
                // Off the list (the file stays).
                self.queue_manager.delete_download(s.id, false);
            }
        }
    }

    /// Changes a setting and saves it at once (Options › Link grabber edits live).
    fn edit_settings(&mut self, f: impl FnOnce(&mut Settings)) {
        f(&mut self.settings);
        let to_save = self.settings.clone();
        if let Err(e) = Config::load().update(|s| *s = to_save) {
            self.set_note(format!("Couldn't save settings: {}", e));
        }
        self.queue_manager.update_settings(self.settings.clone());
    }

    /// Keeps the computer awake while something is downloading (Windows: per-thread request
    /// on the UI thread; macOS / Linux: not implemented yet).
    fn update_sleep_block(&mut self) {
        let busy = self.settings.prevent_sleep && self.downloads.iter().any(|d| d.status == DownloadStatus::Downloading);
        if busy == self.awake_requested {
            return;
        }
        self.awake_requested = busy;
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
            // SAFETY: plain flags; no pointers.
            unsafe { SetThreadExecutionState(if busy { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
        }
    }

    /// One speed sample a second for the Speed tab (five minutes kept).
    fn sample_speed(&mut self) {
        use crate::ui::speed_graph::SPEED_SAMPLES;
        let total: f64 = self.downloads.iter().map(|d| d.speed_bytes_per_sec).sum();
        self.speed_total.push_back(total);
        let sel = self.selected.first().copied();
        if sel != self.speed_selected_id {
            self.speed_selected.clear();
            self.speed_selected_id = sel;
        }
        let s = sel.and_then(|id| self.downloads.iter().find(|d| d.id == id)).map(|d| d.speed_bytes_per_sec).unwrap_or(0.0);
        self.speed_selected.push_back(s);
        while self.speed_total.len() > SPEED_SAMPLES {
            self.speed_total.pop_front();
        }
        while self.speed_selected.len() > SPEED_SAMPLES {
            self.speed_selected.pop_front();
        }
    }

    fn refresh_torrent_view(&mut self, id: DownloadId) {
        self.torrent_view = self.queue_manager.torrent_details(id).map(|d| (id, d));
    }

    fn apply_theme(&mut self) {
        self.resolved_theme = self.prefs.theme.resolve();
        self.palette = Palette::new(self.resolved_theme, self.prefs.accent);
        self.iced_theme = self.palette.iced_theme(self.resolved_theme == ThemeMode::Dark);
    }

    pub(super) fn find(&self, id: DownloadId) -> Option<&DownloadSnapshot> {
        self.downloads.iter().find(|d| d.id == id)
    }

    pub(super) fn count(&self, f: Filter) -> usize {
        self.downloads.iter().filter(|d| f.matches(d)).count()
    }

    /// Rows shown in the list: filter, search, then sort.
    pub(super) fn visible(&self) -> Vec<&DownloadSnapshot> {
        let q = self.search.trim().to_lowercase();
        let mut rows: Vec<&DownloadSnapshot> = self
            .downloads
            .iter()
            .filter(|d| self.filter.matches(d))
            .filter(|d| self.tag_filter.as_deref().is_none_or(|t| self.queue_manager.has_tag(d.id, t)))
            .filter(|d| self.category_filter.as_deref().is_none_or(|c| self.queue_manager.category_of(d.id).as_deref() == Some(c)))
            .filter(|d| {
                q.is_empty()
                    || d.filename.to_lowercase().contains(&q)
                    || d.url.to_lowercase().contains(&q)
                    || self.queue_manager.comment(d.id).is_some_and(|c| c.to_lowercase().contains(&q))
            })
            .collect();

        let meta = &self.meta;
        let added = |d: &DownloadSnapshot| meta.get(&d.id).map(|m| m.added_at).unwrap_or(0);
        let tried = |d: &DownloadSnapshot| meta.get(&d.id).and_then(|m| m.last_try_at).unwrap_or(0);
        rows.sort_by(|a, b| {
            use std::cmp::Ordering;
            let o = match self.prefs.sort {
                Column::FileName => a.filename.to_lowercase().cmp(&b.filename.to_lowercase()),
                Column::Type => FileCategory::from_filename(&a.filename)
                    .label()
                    .cmp(FileCategory::from_filename(&b.filename).label()),
                Column::Size => a.total_bytes.cmp(&b.total_bytes),
                Column::Downloaded => a.downloaded_bytes.cmp(&b.downloaded_bytes),
                Column::Progress => a.progress_percent.partial_cmp(&b.progress_percent).unwrap_or(Ordering::Equal),
                Column::Status => (a.status as i32).cmp(&(b.status as i32)),
                Column::TimeLeft => a.eta_seconds.unwrap_or(u64::MAX).cmp(&b.eta_seconds.unwrap_or(u64::MAX)),
                Column::TransferRate => a
                    .speed_bytes_per_sec
                    .partial_cmp(&b.speed_bytes_per_sec)
                    .unwrap_or(Ordering::Equal),
                Column::Connections => a.segment_count.cmp(&b.segment_count),
                Column::LastTry => tried(a).cmp(&tried(b)),
                // Added order is the queue order (Move up / down changes it).
                Column::Added => self.queue_manager.order_key(a.id).cmp(&self.queue_manager.order_key(b.id)).then(added(a).cmp(&added(b))),
                Column::SavePath => a.destination.cmp(&b.destination),
                Column::Url => a.url.cmp(&b.url),
                Column::Priority => self.queue_manager.priority(a.id).cmp(&self.queue_manager.priority(b.id)),
            }
            .then(a.id.cmp(&b.id));
            if self.prefs.sort_descending {
                o.reverse()
            } else {
                o
            }
        });
        rows
    }

    pub(super) fn selected_snaps(&self) -> Vec<&DownloadSnapshot> {
        self.selected.iter().filter_map(|id| self.find(*id)).collect()
    }

    /// Recent download folders (Add URL, Link Grabber), newest first, at most 10.
    fn remember_folder(&mut self, folder: &str) {
        let f = folder.trim();
        if f.is_empty() {
            return;
        }
        self.prefs.recent_folders.retain(|x| x != f);
        self.prefs.recent_folders.insert(0, f.to_string());
        self.prefs.recent_folders.truncate(10);
        self.prefs.save();
    }

    fn close_overlays(&mut self) {
        self.menu = None;
        self.context_menu = None;
        self.torrent_dropdown = false;
    }

    /// Videos that failed without yt-dlp can go on now.
    fn continue_with_yt_dlp(&mut self) -> Task<Message> {
        for d in &self.downloads {
            if needs_yt_dlp(d.error_message.as_deref()) {
                self.queue_manager.resume_download(d.id);
            }
        }
        let waiting: Vec<String> = self.link_grabber.rows.iter().filter(|(l, _)| needs_yt_dlp(l.error.as_deref())).map(|(l, _)| l.url.clone()).collect();
        if waiting.is_empty() || self.link_grabber.busy {
            return Task::none();
        }
        self.link_grabber.rows.retain(|(l, _)| !needs_yt_dlp(l.error.as_deref()));
        self.link_grabber.input = text_editor::Content::with_text(&waiting.join("\n"));
        self.update_inner(Message::LgCheck)
    }

    fn set_note(&mut self, note: impl Into<String>) {
        self.status_note = Some(note.into());
    }

    fn default_folder_for(&self, filename: &str, subfolder: bool) -> String {
        let base = PathBuf::from(&self.settings.download_dir);
        if subfolder {
            let cat = self.add.category.unwrap_or_else(|| FileCategory::from_filename(filename));
            base.join(cat.label()).to_string_lossy().to_string()
        } else {
            base.to_string_lossy().to_string()
        }
    }

    fn refresh_add_suggestions(&mut self) {
        if !self.add.filename_edited {
            let is_torrent = crate::services::TorrentServiceImpl::is_torrent_url(&self.add.url);
            self.add.filename = if format::is_supported_link(&self.add.url) && !is_torrent {
                crate::services::NetworkServiceImpl::extract_filename_from_url(self.add.url.trim())
            } else {
                String::new()
            };
        }
        if !self.add.folder_edited {
            let name = self.add.filename.clone();
            self.add.folder = self.default_folder_for(&name, self.add.category_subfolder);
        }
    }

    // ---- update -----------------------------------------------------------------------

    pub fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.update_inner(message);
        let dark = self.resolved_theme == ThemeMode::Dark;
        if self.title_bar_dark != Some(dark) {
            self.title_bar_dark = Some(dark);
            return Task::batch([task, sync_title_bar(dark)]);
        }
        task
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                let snaps = self.queue_manager.get_all_snapshots();
                self.ingest(snaps);
                if self.dialog.is_none() {
                    if let Some((id, path)) = self.queue_manager.take_password_request() {
                        self.prompt_input.clear();
                        self.password_archive = Some(path);
                        self.dialog = Some(Dialog::Prompt(PromptKind::ArchivePassword, id));
                    }
                }
                if self.link_grabber.auto_confirm_at.is_some_and(|at| std::time::Instant::now() >= at) {
                    let t = self.update_inner(Message::LgAdd(true));
                    return t;
                }
                let tooltip = self.title();
                let actions = match self.tray.as_mut() {
                    Some(t) => {
                        t.set_tooltip(&tooltip);
                        t.poll()
                    }
                    None => Vec::new(),
                };
                if !actions.is_empty() {
                    let mut tasks = Vec::new();
                    for act in actions {
                        tasks.push(match act {
                            TrayAction::Show => self.update_inner(Message::ShowWindow),
                            TrayAction::AddUrl => Task::batch([
                                self.update_inner(Message::ShowWindow),
                                self.update_inner(Message::OpenAddDialog),
                            ]),
                            TrayAction::PauseAll => self.update_inner(Message::PauseAll),
                            TrayAction::ResumeAll => self.update_inner(Message::ResumeAll),
                            TrayAction::Exit => self.update_inner(Message::Exit),
                        });
                    }
                    return Task::batch(tasks);
                }
                // Follow Windows light/dark changes (checked every ~5 s).
                self.ticks = self.ticks.wrapping_add(1);
                if crate::services::take_window_request() {
                    return self.update_inner(Message::ShowWindow);
                }
                if self.ticks % 4 == 0 {
                    self.sample_speed();
                    self.update_sleep_block();
                    // Links from websites' Click'n'Load buttons go to the Link Grabber.
                    let incoming = crate::services::ClickNLoadServiceTrait::take_links(crate::services::ClickNLoadServiceImpl::global());
                    if !incoming.is_empty() {
                        let mut text = self.link_grabber.input.text();
                        for l in incoming {
                            text.push_str(&l);
                            text.push('\n');
                        }
                        self.link_grabber.input = text_editor::Content::with_text(text.trim_start());
                        if self.link_grabber.folder.is_empty() {
                            self.link_grabber.folder = self.settings.download_dir.clone();
                        }
                        self.main_tab = MainTab::LinkGrabber;
                        return Task::batch([self.update_inner(Message::LgCheck), self.update_inner(Message::ShowWindow)]);
                    }
                }
                if self.prefs.theme == ThemeMode::System && self.ticks % 20 == 0 {
                    self.apply_theme();
                }
                if let Some(Dialog::TorrentDetails(id)) = self.dialog {
                    if self.ticks % 4 == 0 {
                        self.refresh_torrent_view(id);
                    }
                } else if let [id] = self.selected.as_slice() {
                    // Bottom panel: the selected torrent's trackers, peers and files.
                    let id = *id;
                    let stale = self.torrent_view.as_ref().is_none_or(|(v, _)| *v != id);
                    if (stale || self.ticks % 4 == 0) && self.queue_manager.is_torrent(id) {
                        self.refresh_torrent_view(id);
                    }
                }
                // Clipboard monitor: check about once a second while no dialog is open.
                if self.prefs.monitor_clipboard && self.ticks % 4 == 0 && self.dialog.is_none() {
                    return iced::clipboard::read().map(Message::ClipboardPoll);
                }
            }
            Message::ClipboardPoll(clip) => {
                let link = clip.as_deref().map(format::extract_links).and_then(|l| l.into_iter().next());
                if !self.clip_baseline {
                    // Whatever was on the clipboard when monitoring started isn't "new".
                    self.clip_baseline = true;
                    self.last_clip = link;
                } else if link.is_some() && link != self.last_clip {
                    self.last_clip = link.clone();
                    let known = link.as_ref().is_some_and(|l| self.downloads.iter().any(|d| &d.url == l));
                    if !known && self.dialog.is_none() {
                        return self.update_inner(Message::OpenAddDialog);
                    }
                }
            }
            Message::SnapshotReceived(snap) => {
                self.note_status(&snap, now());
                match self.downloads.iter().position(|d| d.id == snap.id) {
                    Some(i) => self.downloads[i] = snap,
                    None => self.downloads.push(snap),
                }
            }
            Message::CursorMoved(p) => self.cursor = p,
            // A minimized window reports 0 × 0: keep the last real size.
            Message::WindowOpened(size) if size.width > 0.0 => self.window = size,
            Message::WindowResized(size) if size.width > 0.0 => self.window = size * self.scale_factor() as f32,
            Message::WindowOpened(_) | Message::WindowResized(_) => {}
            Message::ListScrolled(x) => {
                return iced::widget::scrollable::scroll_to(list_header_id(), iced::widget::scrollable::AbsoluteOffset { x, y: 0.0 });
            }
            Message::ModifiersChanged(m) => self.modifiers = m,
            Message::KeyPressed(key, mods) => return self.on_key(key, mods),

            Message::OpenLinkGrabber => {
                self.close_overlays();
                if self.link_grabber.folder.is_empty() {
                    self.link_grabber.folder = self.settings.download_dir.clone();
                }
                self.main_tab = MainTab::LinkGrabber;
            }
            Message::SetMainTab(t) => {
                self.close_overlays();
                if t == MainTab::LinkGrabber && self.link_grabber.folder.is_empty() {
                    self.link_grabber.folder = self.settings.download_dir.clone();
                }
                self.main_tab = t;
            }
            Message::LgAction(action) => self.link_grabber.input.perform(action),
            Message::LgClear => {
                self.link_grabber.rows.clear();
                self.link_grabber.only = None;
                self.link_grabber.input = text_editor::Content::new();
            }
            Message::LgCheck => {
                let text = self.link_grabber.input.text();
                let links: Vec<String> = format::extract_links(&text).iter().flat_map(|l| format::expand_pattern(l)).collect();
                if links.is_empty() || self.link_grabber.busy {
                    self.link_grabber.error = links.is_empty().then(|| "Paste some links, or the address of a web page to search, first.".to_string());
                    return Task::none();
                }
                self.link_grabber.busy = true;
                self.link_grabber.error = None;
                if !self.settings.link_grabber.skip_password_search {
                    let found = format::find_passwords(&text);
                    let new: Vec<String> = found.into_iter().filter(|p| !self.settings.extraction.passwords.contains(p)).collect();
                    if !new.is_empty() {
                        let n = new.len();
                        self.edit_settings(|s| s.extraction.passwords.extend(new));
                        self.set_note(format!("Saved {} archive password(s) found in the text", n));
                    }
                }
                let rules = self.settings.link_grabber.clone();
                return Task::perform(
                    async move { crate::services::LinkGrabberServiceImpl.check(links, &rules).await },
                    Message::LgChecked,
                );
            }
            Message::LgChecked(found) => {
                self.link_grabber.only = None; // the new links must be visible
                self.link_grabber.busy = false;
                let mut dupes = 0;
                let split = self.settings.link_grabber.split_by_host;
                for mut l in found {
                    l.choose(crate::constants::VideoChoice {
                        format: self.settings.video_format,
                        quality: crate::constants::VideoQuality(self.settings.video_max_height),
                    });
                    if split && !l.host.is_empty() {
                        l.package = format!("{} ({})", l.package, l.host);
                    }
                    if !self.link_grabber.rows.iter().any(|(r, _)| r.url == l.url) {
                        // Already in the download list: shown, but not ticked.
                        let known = self.downloads.iter().any(|d| d.url == l.url);
                        dupes += known as usize;
                        let pick = !known && l.ticked_at_first();
                        self.link_grabber.rows.push((l, pick));
                    }
                }
                self.link_grabber.input = text_editor::Content::new();
                if dupes > 0 {
                    self.set_note(format!("{} link(s) are already in the download list (not ticked)", dupes));
                }
                let secs = self.settings.link_grabber.auto_confirm_seconds;
                if secs > 0 && self.link_grabber.rows.iter().any(|r| r.1) {
                    self.link_grabber.auto_confirm_at = Some(std::time::Instant::now() + Duration::from_secs(secs as u64));
                }
            }
            Message::LgToggle(i, on) => {
                if let Some(r) = self.link_grabber.rows.get_mut(i) {
                    r.1 = on;
                }
            }
            Message::LgAll(on) => self.link_grabber.tick_shown(on),
            Message::LgOnly(only) => self.link_grabber.only = only,
            Message::LgFolder(v) => self.link_grabber.folder = v,
            Message::LgVideo(i, choice) => {
                self.link_grabber.auto_confirm_at = None; // still choosing
                if let Some((l, _)) = self.link_grabber.rows.get_mut(i) {
                    l.choose(choice);
                }
                self.link_grabber.keep_type_filter();
            }
            Message::LgVideoAll(i) => {
                self.link_grabber.auto_confirm_at = None;
                if let Some(choice) = self.link_grabber.rows.get(i).and_then(|(l, _)| l.video) {
                    for (l, _) in &mut self.link_grabber.rows {
                        l.choose(choice);
                    }
                    self.link_grabber.keep_type_filter();
                    self.set_note(format!("Every video: {}, {}", choice.format, choice.quality));
                }
            }
            Message::LgImport => {
                return Task::perform(
                    async {
                        let f = rfd::AsyncFileDialog::new().add_filter("Link lists", &["crawljob", "txt", "lst"]).pick_file().await?;
                        tokio::fs::read_to_string(f.path()).await.ok()
                    },
                    Message::LgImported,
                );
            }
            Message::LgImported(Some(text)) => {
                let links = crate::services::LinkGrabberServiceTrait::parse_container(&crate::services::LinkGrabberServiceImpl, &text);
                self.link_grabber.input = text_editor::Content::with_text(&links.join("\n"));
                return self.update_inner(Message::LgCheck);
            }
            Message::LgImported(None) => {}
            Message::LgAdd(start) => {
                self.link_grabber.auto_confirm_at = None;
                let folder_text = self.link_grabber.folder.trim().to_string();
                self.remember_folder(&folder_text);
                let base = PathBuf::from(&folder_text);
                let picked = self.link_grabber.take_picked();
                if picked.is_empty() {
                    return Task::none();
                }
                let qm = Arc::clone(&self.queue_manager);
                let n = picked.len();
                // Same file name and size from different sites: one download, the others as mirrors.
                let mut groups: Vec<(crate::services::GrabbedLink, Vec<String>)> = Vec::new();
                for l in picked {
                    let same = groups.iter_mut().find(|(g, _)| l.size.is_some() && g.size == l.size && g.filename.eq_ignore_ascii_case(&l.filename));
                    match same {
                        Some((_, mirrors)) => mirrors.push(l.url),
                        None => groups.push((l, Vec::new())),
                    }
                }
                crate::services::spawn(async move {
                    for (l, mirrors) in groups {
                        // Rule folder, else <chosen folder>\<package>; the package also becomes a tag.
                        let dir = if l.folder.is_empty() { base.join(&l.package) } else { PathBuf::from(&l.folder) };
                        let _ = std::fs::create_dir_all(&dir);
                        let request = crate::services::RequestDetails { referer: l.found_on.clone(), cookies: None };
                        let name = Some(l.filename.clone());
                        let added = match l.video {
                            Some(choice) => qm.add_video(&l.url, Some(dir), name, start, request, choice).await,
                            None => qm.add_download_with(&l.url, Some(dir), name, start, request).await,
                        };
                        match added {
                            Ok(id) => {
                                qm.set_tags(id, vec![l.package.clone()]);
                                if !mirrors.is_empty() {
                                    qm.set_mirrors(id, mirrors);
                                }
                            }
                            Err(e) => tracing::warn!("Link grabber: adding {} failed: {}", l.url, e),
                        }
                    }
                });
                self.set_note(format!("Added {} link(s) from the Link Grabber{}", n, if start { "" } else { " (waiting)" }));
                if self.link_grabber.rows.is_empty() {
                    self.main_tab = MainTab::Downloads;
                }
            }
            Message::RulePattern(v) => self.rule_pattern = v,
            Message::RuleFolder(v) => self.rule_folder = v,
            Message::RuleAdd => {
                if !self.rule_pattern.trim().is_empty() {
                    let rule = crate::config::PackagizerRule {
                        pattern: self.rule_pattern.trim().into(),
                        folder: self.rule_folder.trim().into(),
                        package: String::new(),
                        host: std::mem::take(&mut self.rule_host).trim().into(),
                        rename: std::mem::take(&mut self.rule_rename).trim().into(),
                    };
                    self.edit_settings(|s| s.link_grabber.packagizer.push(rule));
                    self.rule_pattern.clear();
                    self.rule_folder.clear();
                }
            }
            Message::RuleRemove(i) => self.edit_settings(|s| {
                if i < s.link_grabber.packagizer.len() {
                    s.link_grabber.packagizer.remove(i);
                }
            }),
            Message::FilterInput(v) => self.filter_input = v,
            Message::FilterAdd => {
                let f = self.filter_input.trim().to_string();
                if !f.is_empty() {
                    self.edit_settings(|s| s.link_grabber.link_filter.push(f));
                    self.filter_input.clear();
                }
            }
            Message::FilterRemove(i) => self.edit_settings(|s| {
                if i < s.link_grabber.link_filter.len() {
                    s.link_grabber.link_filter.remove(i);
                }
            }),
            Message::PasswordInput(v) => self.password_input = v,
            Message::PasswordAdd => {
                let pw = self.password_input.clone();
                if !pw.is_empty() {
                    self.edit_settings(|s| s.extraction.passwords.push(pw));
                    self.password_input.clear();
                }
            }
            Message::PasswordRemove(i) => self.edit_settings(|s| {
                if i < s.extraction.passwords.len() {
                    s.extraction.passwords.remove(i);
                }
            }),
            Message::ExtractEnabled(b) => self.edit_settings(|s| s.extraction.enabled = b),
            Message::ExtractDelete(b) => self.edit_settings(|s| s.extraction.delete_after = b),
            Message::ExtractSubfolder(b) => self.edit_settings(|s| s.extraction.into_subfolder = b),
            Message::SevenZipPath(v) => self.edit_settings(|s| s.extraction.seven_zip_path = v),
            Message::ClickNLoad(b) => {
                self.edit_settings(|s| s.click_n_load = b);
                crate::services::ClickNLoadServiceTrait::set_enabled(crate::services::ClickNLoadServiceImpl::global(), b);
            }
            Message::PreventSleep(b) => self.edit_settings(|s| s.prevent_sleep = b),
            Message::ReconnectCommand(v) => self.edit_settings(|s| s.reconnect_command = v),
            Message::StopAfterThis => {
                self.close_overlays();
                let id = self.selected.first().copied();
                let same = id.is_some() && id == self.queue_manager.stop_sign();
                self.queue_manager.set_stop_sign(if same { None } else { id });
                self.set_note(if same { "Stop sign removed" } else { "Nothing new will start after this download finishes" });
            }
            Message::SkipSelected(skip) => {
                self.close_overlays();
                for id in self.selected.clone() {
                    self.queue_manager.set_skipped(id, skip);
                }
                self.set_note(if skip { "Skipped (Resume all leaves them alone)" } else { "No longer skipped" });
            }
            Message::ForceStartSelected => {
                self.close_overlays();
                for id in self.selected.clone() {
                    self.queue_manager.force_start(id);
                }
            }
            Message::OpenPrompt(kind) => {
                self.close_overlays();
                let found = self.selected.first().and_then(|id| self.find(*id)).map(|d| {
                    (d.id, match kind {
                        PromptKind::Rename => d.filename.clone(),
                        PromptKind::EditAddress => d.url.clone(),
                        PromptKind::Comment => self.queue_manager.comment(d.id).unwrap_or_default(),
                        PromptKind::ArchivePassword => String::new(),
                        PromptKind::RemoteAddress => String::new(),
                        PromptKind::SpeedLimit => self.queue_manager.speed_limit(d.id).to_string(),
                    })
                });
                if let Some((id, value)) = found {
                    self.prompt_input = value;
                    self.dialog = Some(Dialog::Prompt(kind, id));
                }
            }
            Message::PromptInput(v) => self.prompt_input = v,
            Message::PromptOk => {
                if let Some(Dialog::Prompt(kind, id)) = self.dialog.clone() {
                    let r = match kind {
                        PromptKind::Rename => self.queue_manager.rename(id, &self.prompt_input),
                        PromptKind::EditAddress => self.queue_manager.change_url(id, &self.prompt_input),
                        PromptKind::Comment => {
                            self.queue_manager.set_comment(id, &self.prompt_input);
                            Ok(())
                        }
                        PromptKind::SpeedLimit => match self.prompt_input.trim().parse::<u64>() {
                            Ok(k) => {
                                self.queue_manager.set_speed_limit(id, k);
                                Ok(())
                            }
                            Err(_) => Err("type a number of KB/s (0 = no limit)".to_string()),
                        },
                        PromptKind::RemoteAddress => {
                            let mut addr = self.prompt_input.trim().to_string();
                            if !addr.contains("://") {
                                addr = format!("http://{}", addr);
                            }
                            if url::Url::parse(&addr).is_ok_and(|u| u.port().is_none() && u.scheme() == "http") {
                                addr = format!("{}:{}", addr.trim_end_matches('/'), self.settings.web_ui.port);
                            }
                            PlatformServiceImpl.open_path(std::path::Path::new(&addr), false);
                            Ok(())
                        }
                        PromptKind::ArchivePassword => {
                            let pw = self.prompt_input.clone();
                            if !pw.is_empty() && !self.settings.extraction.passwords.contains(&pw) {
                                self.edit_settings(|s| s.extraction.passwords.push(pw));
                            }
                            if let Some(path) = self.password_archive.take() {
                                self.dialog = None;
                                let settings = self.settings.extraction.clone();
                                self.set_note("Extracting with the new password…");
                                return Task::perform(
                                    async move {
                                        tokio::task::spawn_blocking(move || crate::services::ExtractServiceImpl.extract(&path, &settings).map(|p| p.display().to_string()))
                                            .await
                                            .unwrap_or_else(|e| Err(e.to_string()))
                                    },
                                    Message::Extracted,
                                );
                            }
                            Ok(())
                        }
                    };
                    match r {
                        Ok(()) => {
                            self.dialog = None;
                            self.set_note(match kind {
                                PromptKind::Rename => "Renamed",
                                PromptKind::EditAddress => "Address changed; Resume continues from where it stopped",
                                PromptKind::Comment => "Comment saved",
                                PromptKind::ArchivePassword => "Password saved",
                                PromptKind::RemoteAddress => "Opened the other computer's web interface",
                                PromptKind::SpeedLimit => "Speed limit set for this download",
                            });
                        }
                        Err(e) => self.set_note(format!("Not changed: {}", e)),
                    }
                }
            }
            Message::OpenAddressInBrowser => {
                self.close_overlays();
                if let Some(u) = self.selected.first().and_then(|id| self.find(*id)).map(|d| d.url.clone()).filter(|u| u.starts_with("http")) {
                    PlatformServiceImpl.open_path(std::path::Path::new(&u), false);
                }
            }
            Message::ExtractNow => {
                self.close_overlays();
                if let Some(d) = self.selected.first().and_then(|id| self.find(*id)) {
                    let path = PathBuf::from(&d.destination);
                    let settings = self.settings.extraction.clone();
                    self.set_note(format!("Extracting {}…", d.filename));
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || crate::services::ExtractServiceImpl.extract(&path, &settings).map(|p| p.display().to_string()))
                                .await
                                .unwrap_or_else(|e| Err(e.to_string()))
                        },
                        Message::Extracted,
                    );
                }
            }
            Message::Extracted(Ok(dir)) => self.set_note(format!("Extracted into {}", dir)),
            Message::Extracted(Err(e)) => self.set_note(format!("Not extracted: {}", e)),
            Message::LgCancelAutoConfirm => self.link_grabber.auto_confirm_at = None,
            Message::RuleFrom(v) => self.rule_from = v,
            Message::RuleTo(v) => self.rule_to = v,
            Message::RewriteAdd | Message::NameRuleAdd => {
                let rule = crate::config::ReplaceRule { pattern: self.rule_from.trim().to_string(), replacement: self.rule_to.clone() };
                if rule.pattern.is_empty() || regex::Regex::new(&rule.pattern).is_err() {
                    self.set_note("That isn't a valid pattern (regular expression)");
                    return Task::none();
                }
                if matches!(message, Message::RewriteAdd) {
                    self.edit_settings(|s| s.link_grabber.url_rewrite.push(rule));
                } else {
                    self.edit_settings(|s| s.filename_rules.push(rule));
                }
                self.rule_from.clear();
                self.rule_to.clear();
            }
            Message::RewriteRemove(i) => self.edit_settings(|s| {
                if i < s.link_grabber.url_rewrite.len() {
                    s.link_grabber.url_rewrite.remove(i);
                }
            }),
            Message::NameRuleRemove(i) => self.edit_settings(|s| {
                if i < s.filename_rules.len() {
                    s.filename_rules.remove(i);
                }
            }),
            Message::SkipInput(v) => self.skip_input = v,
            Message::SkipAdd => {
                let p = self.skip_input.trim().to_string();
                if !p.is_empty() {
                    self.edit_settings(|s| s.extraction.skip_patterns.push(p));
                    self.skip_input.clear();
                }
            }
            Message::SkipRemove(i) => self.edit_settings(|s| {
                if i < s.extraction.skip_patterns.len() {
                    s.extraction.skip_patterns.remove(i);
                }
            }),
            Message::SetAutoConfirm(v) => self.edit_settings(|s| s.link_grabber.auto_confirm_seconds = v.trim().parse().unwrap_or(0)),
            Message::SetPerHost(v) => self.edit_settings(|s| s.max_downloads_per_host = v.trim().parse().unwrap_or(0)),
            Message::SetMinFree(v) => self.edit_settings(|s| s.min_free_space_mb = v.trim().parse().unwrap_or(0)),
            Message::SetFfmpegPath(v) => self.edit_settings(|s| s.ffmpeg_path = v),
            Message::ExtractFolder(v) => self.edit_settings(|s| s.extraction.custom_folder = v),
            Message::ToggleSetting(which, on) => self.edit_settings(|s| match which {
                SettingToggle::KeepServerDate => s.keep_server_date = on,
                SettingToggle::AutoStartOnLaunch => s.auto_start_on_launch = on,
                SettingToggle::RemoveWhenFinished => s.remove_when_finished = on,
                SettingToggle::SilentMode => s.silent_mode = on,
                SettingToggle::DeepExtraction => s.extraction.deep = on,
                SettingToggle::DeleteInfoFiles => s.extraction.delete_info_files = on,
                SettingToggle::NotifyAdded => s.notify_added = on,
                SettingToggle::NotifyFinished => s.notify_finished = on,
                SettingToggle::NotifyFailed => s.notify_failed = on,
                SettingToggle::ConfirmExit => s.confirm_exit_downloading = on,
                SettingToggle::SplitByHost => s.link_grabber.split_by_host = on,
                SettingToggle::SearchPasswords => s.link_grabber.skip_password_search = !on,
                SettingToggle::ExtractLowPriority => s.extraction.low_priority = on,
                SettingToggle::DebugLog => s.debug_log = on,
                SettingToggle::AutoReconnect => s.auto_reconnect = on,
                SettingToggle::AskArchivePassword => s.ask_archive_password = on,
                SettingToggle::SilentWhenHidden => s.silent_when_hidden = on,
            }),
            Message::SetNumber(which, v) => {
                let n: u32 = v.trim().parse().unwrap_or(0);
                self.edit_settings(|s| match which {
                    NumberSetting::MinBattery => s.min_battery_percent = n.min(100),
                    NumberSetting::BackupMinutes => s.backup_minutes = n,
                    NumberSetting::ConnectTimeout => s.connect_timeout_secs = n,
                    NumberSetting::ReadTimeout => s.read_timeout_secs = n,
                    NumberSetting::VideoMaxHeight => s.video_max_height = n,
                    NumberSetting::LogDays => s.log_keep_days = n,
                    NumberSetting::ExtraBelowKbps => s.extra_when_below_kbps = n,
                    NumberSetting::ExtraDownloads => s.extra_downloads = n.min(20),
                    NumberSetting::Mp3Bitrate => s.mp3_bitrate_kbps = n.clamp(32, 320),
                });
            }
            Message::SetIpVersion(v) => self.edit_settings(|s| s.ip_version = v),
            Message::SetVideoFormat(v) => self.edit_settings(|s| s.video_format = v),
            Message::SetExtractExists(v) => self.edit_settings(|s| s.extraction.if_exists = v),
            Message::MoveSelected(to) => {
                self.close_overlays();
                let ids = self.selected.clone();
                self.queue_manager.move_downloads(&ids, to);
                self.prefs.sort = Column::Added;
                self.prefs.sort_descending = false;
            }
            Message::ResetSelected => {
                self.close_overlays();
                for id in self.selected.clone() {
                    if let Err(e) = self.queue_manager.reset(id) {
                        self.set_note(format!("Not reset: {}", e));
                        return Task::none();
                    }
                }
                self.set_note("Reset: the download starts over when resumed");
            }
            Message::RemoveMissingFiles => {
                self.close_overlays();
                let n = self.queue_manager.remove_missing_files();
                self.set_note(format!("Removed {} finished download(s) whose files are gone", n));
            }
            Message::ShowArchiveContents => {
                self.close_overlays();
                if let Some(d) = self.selected.first().and_then(|id| self.find(*id)) {
                    let path = PathBuf::from(&d.destination);
                    let name = d.filename.clone();
                    let ex = self.settings.extraction.clone();
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || {
                                let seven = crate::services::ExtractServiceImpl::seven_zip(&ex).ok_or("7-Zip isn't installed")?;
                                let mut cmd = std::process::Command::new(seven);
                                cmd.arg("l").arg("-p").arg(&path);
                                #[cfg(windows)]
                                {
                                    use std::os::windows::process::CommandExt;
                                    cmd.creation_flags(0x0800_0000);
                                }
                                let out = cmd.output().map_err(|e| e.to_string())?;
                                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                                // Keep the file table (after the "----" line), not 7-Zip's banner.
                                let table = text.find("   Date").map(|i| text[i..].to_string()).unwrap_or(text);
                                Ok((name, table))
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                        },
                        Message::ArchiveListed,
                    );
                }
            }
            Message::ArchiveListed(Ok((name, text))) => self.dialog = Some(Dialog::TextView(format!("Contents of {}", name), text)),
            Message::ArchiveListed(Err(e)) => self.set_note(format!("Couldn't list the archive: {}", e)),
            Message::ConvertMp3 => {
                self.close_overlays();
                if let Some(d) = self.selected.first().and_then(|id| self.find(*id)) {
                    let src = PathBuf::from(&d.destination);
                    let dst = src.with_extension("mp3");
                    let ff = crate::services::ffmpeg_program(&self.settings.ffmpeg_path);
                    let rate = format!("{}k", self.settings.mp3_bitrate_kbps.clamp(32, 320));
                    self.set_note(format!("Converting {} to MP3…", d.filename));
                    return Task::perform(
                        async move {
                            let mut cmd = tokio::process::Command::new(ff);
                            cmd.arg("-y").arg("-i").arg(&src).args(["-vn", "-b:a", &rate]).arg(&dst);
                            #[cfg(windows)]
                            cmd.creation_flags(0x0800_0000);
                            match cmd.output().await {
                                Ok(o) if o.status.success() => Ok(dst.display().to_string()),
                                Ok(_) => Err("FFmpeg couldn't convert this file".into()),
                                Err(e) => Err(format!("FFmpeg didn't start ({})", e)),
                            }
                        },
                        Message::Converted,
                    );
                }
            }
            Message::Converted(Ok(p)) => self.set_note(format!("Saved {}", p)),
            Message::Converted(Err(e)) => self.set_note(format!("Not converted: {}", e)),
            Message::CheckNewer => {
                self.close_overlays();
                if let Some(id) = self.selected.first().copied() {
                    let qm = Arc::clone(&self.queue_manager);
                    self.set_note("Asking the server…");
                    return Task::perform(async move { qm.check_newer(id).await }, Message::CheckedNewer);
                }
            }
            Message::CheckedNewer(Ok(m)) => self.set_note(m),
            Message::CheckedNewer(Err(e)) => self.set_note(format!("Couldn't check: {}", e)),
            Message::CreatePortable => {
                self.close_overlays();
                return Task::perform(
                    async {
                        let dir = rfd::AsyncFileDialog::new().set_title("Folder for the portable copy (e.g. on a USB drive)").pick_folder().await?;
                        let target = dir.path().join("RIDE");
                        Some(tokio::task::spawn_blocking(move || create_portable(&target)).await.unwrap_or_else(|e| Err(e.to_string())))
                    },
                    Message::PortableCreated,
                );
            }
            Message::PortableCreated(Some(Ok(p))) => self.set_note(format!("Portable copy in {}", p)),
            Message::PortableCreated(Some(Err(e))) => self.set_note(format!("Portable copy failed: {}", e)),
            Message::PortableCreated(None) => {}
            Message::LoadIcons => {
                if !self.prefs.show_site_icons {
                    return Task::none();
                }
                let dir = crate::config::Config::app_data_dir().join("icons");
                let hosts: Vec<String> = self
                    .downloads
                    .iter()
                    .filter_map(|d| url::Url::parse(&d.url).ok().filter(|u| matches!(u.scheme(), "http" | "https")).and_then(|u| u.host_str().map(str::to_string)))
                    .filter(|h| !self.icon_requests.contains(h))
                    .take(4)
                    .collect();
                let mut tasks = Vec::new();
                for host in hosts {
                    self.icon_requests.insert(host.clone());
                    let file = dir.join(format!("{}.ico", host.replace([':', '/', '\\'], "_")));
                    if let Ok(bytes) = std::fs::read(&file) {
                        self.site_icons.insert(host, (!bytes.is_empty()).then(|| iced::widget::image::Handle::from_bytes(bytes)));
                        continue;
                    }
                    tasks.push(Task::perform(
                        async move {
                            let got = match crate::services::NetworkServiceImpl::for_url(&format!("https://{}/", host)) {
                                Ok(c) => c.fetch_bytes(&format!("https://{}/favicon.ico", host)).await.ok().map(|b| b.to_vec()),
                                Err(_) => None,
                            };
                            // Only small real images (ICO, PNG, GIF, JPEG); anything else counts as none.
                            let ok = got.filter(|b| b.len() < 200_000 && (b.starts_with(&[0, 0, 1, 0]) || b.starts_with(b"\x89PNG") || b.starts_with(b"GIF8") || b.starts_with(&[0xFF, 0xD8])));
                            let _ = std::fs::create_dir_all(file.parent().unwrap_or(std::path::Path::new(".")));
                            let _ = std::fs::write(&file, ok.as_deref().unwrap_or(&[]));
                            (host, ok)
                        },
                        |(h, b)| Message::IconLoaded(h, b),
                    ));
                }
                return Task::batch(tasks);
            }
            Message::IconLoaded(host, bytes) => {
                self.site_icons.insert(host, bytes.map(iced::widget::image::Handle::from_bytes));
            }
            Message::ToggleSiteIcons => {
                self.prefs.show_site_icons = !self.prefs.show_site_icons;
                self.prefs.save();
            }
            Message::SetPacUrl(v) => self.edit_settings(|s| s.proxy.pac_url = v),
            Message::FontLoaded => {}
            Message::TestArchive => {
                self.close_overlays();
                if let Some(d) = self.selected.first().and_then(|id| self.find(*id)) {
                    let path = PathBuf::from(&d.destination);
                    let ex = self.settings.extraction.clone();
                    self.set_note("Testing the archive…");
                    return Task::perform(
                        async move { tokio::task::spawn_blocking(move || crate::services::ExtractServiceImpl.test(&path, &ex)).await.unwrap_or_else(|e| Err(e.to_string())) },
                        Message::ArchiveTested,
                    );
                }
            }
            Message::ArchiveTested(Ok(m)) => self.set_note(m),
            Message::ArchiveTested(Err(e)) => self.set_note(format!("Archive test failed: {}", e)),
            Message::SetRowHeight(v) => {
                self.prefs.row_height = v.trim().parse().unwrap_or(22);
                crate::ui::view::set_row_height(self.prefs.row_height);
                self.prefs.save();
            }
            Message::SetUpdateHours(v) => {
                self.prefs.update_every_hours = v.trim().parse().unwrap_or(0);
                self.prefs.save();
            }
            Message::UpdateTick => {
                let h = self.prefs.update_every_hours;
                if self.prefs.check_updates && h > 0 && self.last_update_check.elapsed() >= Duration::from_secs(h as u64 * 3600) {
                    self.last_update_check = std::time::Instant::now();
                    return check_updates_task(false);
                }
            }
            Message::SetSubtitles(v) => self.edit_settings(|s| s.video_subtitles = v),
            Message::SetSubPath(v) => self.edit_settings(|s| s.extraction.sub_path = v),
            Message::DeepSkipInput(v) => self.deep_skip_input = v,
            Message::DeepSkipAdd => {
                let p = self.deep_skip_input.trim().to_string();
                if !p.is_empty() {
                    self.edit_settings(|s| s.extraction.deep_skip_patterns.push(p));
                    self.deep_skip_input.clear();
                }
            }
            Message::DeepSkipRemove(i) => self.edit_settings(|s| {
                if i < s.extraction.deep_skip_patterns.len() {
                    s.extraction.deep_skip_patterns.remove(i);
                }
            }),
            Message::SiteCookies(v) => self.site_cookies = v,
            Message::ToggleExtract(which, on) => self.edit_settings(|s| match which {
                0 => s.extraction.flatten_single = on,
                _ => s.extraction.to_recycle_bin = on,
            }),
            Message::AbortExtraction => {
                self.close_overlays();
                crate::services::r#impl::extract_service_impl::abort_extractions();
                self.set_note("Extraction stopped (files already extracted stay)");
            }
            Message::GrabSaveOffline => {
                let url = self.grabber.url.trim().to_string();
                let depth = self.grabber.depth;
                if url.is_empty() {
                    return Task::none();
                }
                self.set_note("Saving the site's pages for offline browsing…");
                return Task::perform(
                    async move {
                        let dir = rfd::AsyncFileDialog::new().set_title("Folder for the offline copy").pick_folder().await?;
                        let path = dir.path().to_path_buf();
                        Some(
                            crate::services::GrabberServiceImpl
                                .save_offline(&url, depth, &path)
                                .await
                                .map(|n| format!("Saved {} page(s) to {} (open index.html)", n, path.display())),
                        )
                    },
                    Message::GrabOfflineSaved,
                );
            }
            Message::GrabOfflineSaved(Some(Ok(m))) => self.set_note(m),
            Message::GrabOfflineSaved(Some(Err(e))) => self.set_note(format!("Offline copy failed: {}", e)),
            Message::GrabOfflineSaved(None) => {}
            Message::Zoom(step) => {
                self.prefs.ui_scale = if step == 0 { 1.0 } else { (self.prefs.ui_scale + step as f32 * 0.1).clamp(0.75, 2.0) };
                self.prefs.save();
                self.set_note(format!("Zoom {}%", (self.prefs.ui_scale * 100.0).round()));
            }
            Message::SetShortcut(action, v) => {
                let key: String = v.trim().chars().last().map(|c| c.to_ascii_lowercase().to_string()).unwrap_or_default();
                self.prefs.shortcuts.insert(action.to_string(), key);
                self.prefs.save();
            }
            Message::SetHiddenMenu(v) => {
                self.prefs.hidden_menu_items = v.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                if v.ends_with(',') || v.ends_with(", ") {
                    self.prefs.hidden_menu_items.push(String::new()); // keep the trailing comma while typing
                }
                self.prefs.save();
            }
            Message::SetLanguage(entry) => {
                self.prefs.language = crate::ui::i18n::code_from_display(&entry);
                self.prefs.save();
                self.set_note("The language changes the next time the app starts");
            }
            Message::ExportLanguageTemplate => match crate::ui::i18n::export_template() {
                Ok(p) => {
                    self.set_note(format!("Template saved: translate the values, save as lang\\<code>.json ({})", p.display()));
                    open_path(&p.parent().map(|d| d.display().to_string()).unwrap_or_default(), false);
                }
                Err(e) => self.set_note(format!("Couldn't save the template: {}", e)),
            },
            Message::OpenRemote => {
                self.close_overlays();
                self.prompt_input.clear();
                self.dialog = Some(Dialog::Prompt(PromptKind::RemoteAddress, 0));
            }
            Message::SiteFrom(v) => self.site_from = v,
            Message::SiteUa(v) => self.site_ua = v,
            Message::SiteProxy(v) => self.site_proxy = v,
            Message::SiteRuleAdd => {
                let rule = crate::config::SiteRule {
                    pattern: self.site_from.trim().into(),
                    user_agent: self.site_ua.trim().into(),
                    proxy: self.site_proxy.trim().into(),
                    cookies: std::mem::take(&mut self.site_cookies).trim().into(),
                };
                if rule.pattern.is_empty() {
                    return Task::none();
                }
                self.edit_settings(|s| s.site_rules.push(rule));
                self.site_from.clear();
                self.site_ua.clear();
                self.site_proxy.clear();
            }
            Message::SiteRuleRemove(i) => self.edit_settings(|s| {
                if i < s.site_rules.len() {
                    s.site_rules.remove(i);
                }
            }),
            Message::CrawlFrom(v) => self.crawl_from = v,
            Message::CrawlTypes(v) => self.crawl_types = v,
            Message::CrawlActionPicked(v) => self.crawl_action = v,
            Message::CrawlRuleAdd => {
                let rule = crate::config::CrawlerRule { pattern: self.crawl_from.trim().into(), action: self.crawl_action, file_types: self.crawl_types.trim().into() };
                if rule.pattern.is_empty() {
                    return Task::none();
                }
                self.edit_settings(|s| s.link_grabber.crawler_rules.push(rule));
                self.crawl_from.clear();
                self.crawl_types.clear();
            }
            Message::CrawlRuleRemove(i) => self.edit_settings(|s| {
                if i < s.link_grabber.crawler_rules.len() {
                    s.link_grabber.crawler_rules.remove(i);
                }
            }),
            Message::RuleHost(v) => self.rule_host = v,
            Message::RuleRename(v) => self.rule_rename = v,
            Message::FindRouter => {
                self.set_note("Looking for a UPnP router…");
                return Task::perform(
                    async {
                        tokio::task::spawn_blocking(|| crate::services::r#impl::network_service_impl::upnp_find().map(|(c, _)| c))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::RouterFound,
                );
            }
            Message::RouterFound(Ok(c)) => self.set_note(format!("Router found ({}); type upnp as the reconnect command", c)),
            Message::RouterFound(Err(e)) => self.set_note(format!("Router not found: {}", e)),
            Message::GrabSaveProject => {
                let p = crate::config::GrabberProject {
                    url: self.grabber.url.trim().to_string(),
                    depth: self.grabber.depth,
                    extensions: self.grabber.extensions.clone(),
                    every_hours: 24,
                    last_run: chrono::Utc::now().timestamp(),
                };
                if p.url.is_empty() {
                    return Task::none();
                }
                self.edit_settings(|s| s.grabber_projects.push(p));
                self.set_note("Saved: this scan runs again every 24 hours and adds new files");
            }
            Message::ProjectRemove(i) => self.edit_settings(|s| {
                if i < s.grabber_projects.len() {
                    s.grabber_projects.remove(i);
                }
            }),
            Message::BatchPrefix(v) => self.batch_prefix = v,
            Message::BatchSuffix(v) => self.batch_suffix = v,
            Message::BatchNumbered(v) => self.batch_numbered = v,
            Message::BatchKeepName(v) => self.batch_keep_name = v,
            Message::BackupNow => match self.queue_manager.backup_list() {
                Ok(p) => self.set_note(format!("List saved to {}", p.display())),
                Err(e) => self.set_note(format!("Backup failed: {}", e)),
            },
            Message::ReconnectNow => {
                self.close_overlays();
                let cmd = self.settings.reconnect_command.trim().to_string();
                if cmd.is_empty() {
                    self.set_note("Set a reconnect command first (Options › Link grabber)");
                    return Task::none();
                }
                self.set_note("Reconnecting…");
                crate::services::spawn(async move {
                    let ok = tokio::task::spawn_blocking(move || crate::services::r#impl::queue_service_impl::run_reconnect_command(&cmd))
                    .await
                    .unwrap_or(false);
                    tracing::info!("Reconnect command {}", if ok { "finished" } else { "failed" });
                });
            }
            Message::OpenGrabber => {
                self.close_overlays();
                self.dialog = Some(Dialog::Grabber);
            }
            Message::GrabUrl(v) => self.grabber.url = v,
            Message::GrabDepth(d) => self.grabber.depth = d.clamp(0, 3),
            Message::GrabExtensions(v) => self.grabber.extensions = v,
            Message::RunGrab => {
                if self.grabber.busy {
                    return Task::none();
                }
                let exts = crate::services::GrabberServiceImpl::parse_extensions(&self.grabber.extensions);
                if exts.is_empty() {
                    self.grabber.error = Some("List at least one file type, e.g. zip pdf mp4".into());
                    return Task::none();
                }
                let (url, depth) = (self.grabber.url.trim().to_string(), self.grabber.depth);
                self.grabber.busy = true;
                self.grabber.error = None;
                return Task::perform(
                    async move { crate::services::GrabberServiceImpl.crawl(&url, depth, 300, &exts, |_| {}).await },
                    Message::GrabDone,
                );
            }
            Message::GrabDone(r) => {
                self.grabber.busy = false;
                self.grabber.scanned = true;
                match r {
                    Ok(found) => self.grabber.found = found.into_iter().map(|f| (f, true)).collect(),
                    Err(e) => self.grabber.error = Some(e),
                }
            }
            Message::GrabToggle(i, on) => {
                if let Some(f) = self.grabber.found.get_mut(i) {
                    f.1 = on;
                }
            }
            Message::GrabAll(on) => self.grabber.found.iter_mut().for_each(|f| f.1 = on),
            Message::GrabDownload => {
                let picked: Vec<String> = self.grabber.found.iter().filter(|f| f.1).map(|f| f.0.clone()).collect();
                if picked.is_empty() {
                    return Task::none();
                }
                let qm = Arc::clone(&self.queue_manager);
                let n = picked.len();
                crate::services::spawn(async move {
                    for url in picked {
                        // Added waiting; the queue starts them as slots free up.
                        if let Err(e) = qm.add_download(&url, None, false).await {
                            tracing::warn!("Site grabber: adding {} failed: {}", url, e);
                        }
                    }
                });
                self.dialog = None;
                self.set_note(format!("Added {} file(s) from the site grabber (Resume all to start)", n));
            }
            Message::Preview => {
                self.close_overlays();
                if let Some(id) = self.selected.first().copied() {
                    match self.queue_manager.preview_path(id) {
                        Ok(path) => {
                            PlatformServiceImpl.open_path(&path, false);
                            self.set_note("Opened in your default player (only the part downloaded so far plays)");
                        }
                        Err(e) => self.set_note(e),
                    }
                }
            }
            Message::OpenCategory => {
                self.close_overlays();
                if !self.selected.is_empty() {
                    self.dialog = Some(Dialog::Category(self.selected.clone()));
                }
            }
            Message::SetCategory(name) => {
                if let Some(Dialog::Category(ids)) = self.dialog.take() {
                    for id in &ids {
                        self.queue_manager.set_category(*id, name.as_deref(), self.cat_move);
                    }
                    self.set_note(match &name {
                        Some(n) => format!("{} item(s) in category {}", ids.len(), n),
                        None => format!("Category removed from {} item(s)", ids.len()),
                    });
                }
            }
            Message::CatName(v) => self.cat_name = v,
            Message::CatFolder(v) => self.cat_folder = v,
            Message::CatMove(b) => self.cat_move = b,
            Message::CatAdd => {
                let name = self.cat_name.trim().to_string();
                if !name.is_empty() {
                    let mut s = self.queue_manager.torrent_settings();
                    s.categories.retain(|c| c.name != name);
                    s.categories.push(crate::config::TorrentCategory { name, save_path: self.cat_folder.trim().to_string() });
                    let _ = self.queue_manager.update_torrent_settings(s);
                    self.cat_name.clear();
                    self.cat_folder.clear();
                }
            }
            Message::CatRemove(name) => self.queue_manager.remove_category(&name),
            Message::SelectCategory(c) => {
                self.filter = Filter::All;
                self.tag_filter = None;
                self.category_filter = Some(c);
                self.close_overlays();
            }
            Message::OpenSearch => {
                self.close_overlays();
                self.main_tab = MainTab::Search;
            }
            Message::RunSearch => {
                let q = self.tsearch.query.trim().to_string();
                if q.is_empty() || self.tsearch.busy {
                    return Task::none();
                }
                let disabled = self.queue_manager.torrent_settings().disabled_search_plugins;
                let choice = self.tsearch.plugin_choice.clone();
                let plugins: Vec<crate::services::SearchPlugin> = crate::services::SearchServiceImpl
                    .installed(&disabled)
                    .into_iter()
                    // "Only enabled" (default), "All plugins" (disabled ones too) or one plugin.
                    .filter(|p| match choice.as_str() {
                        "" | "Only enabled" => p.enabled && !crate::services::SearchServiceImpl::needs_setup(p),
                        "All plugins" => true,
                        name => p.name == name,
                    })
                    .collect();
                if plugins.is_empty() {
                    self.tsearch.errors = vec!["No search plugin is ready: install one here, or fill in its settings under Manage.".into()];
                    return self.update_inner(Message::OpenPlugins);
                }
                self.tsearch.busy = true;
                self.tsearch.errors.clear();
                let cat = self.tsearch.category;
                return Task::perform(
                    async move { crate::services::SearchServiceImpl.search(&plugins, &q, cat).await },
                    |(r, e)| Message::SearchDone(r, e),
                );
            }
            Message::SearchQuery(q) => self.tsearch.query = q,
            Message::SearchDone(results, errors) => {
                self.tsearch.busy = false;
                self.tsearch.searched = true;
                self.tsearch.results = results;
                self.tsearch.errors = errors;
            }
            Message::SearchDownload(i) => {
                if let Some(r) = self.tsearch.results.get(i) {
                    let link = r.link.clone();
                    self.set_note(format!("Adding {}…", r.title));
                    return Task::perform(
                        async move { crate::services::SearchServiceImpl.resolve(&link).await },
                        Message::SearchAdded,
                    );
                }
            }
            Message::SearchAdded(Ok(source)) => {
                let qm = Arc::clone(&self.queue_manager);
                crate::services::spawn(async move {
                    if let Err(e) = qm.add_download(&source, None, true).await {
                        tracing::warn!("Adding a search result failed: {}", e);
                    }
                });
                self.set_note("Torrent added");
            }
            Message::SearchAdded(Err(e)) => self.set_note(format!("Couldn't add it: {}", e)),
            Message::SearchTogglePlugins => {
                self.close_overlays();
                self.dialog = Some(Dialog::SearchPlugins);
            }
            Message::PluginShowLink => self.tsearch.show_link_input = true,
            Message::SearchFilter(v) => self.tsearch.filter = v,
            Message::SearchMinSeeds(v) => self.tsearch.min_seeds = v,
            Message::SearchMinMb(v) => self.tsearch.min_mb = v,
            Message::SearchMaxMb(v) => self.tsearch.max_mb = v,
            Message::SearchOpenPage(i) => {
                if let Some(r) = self.tsearch.results.get(i).filter(|r| r.page.starts_with("http")) {
                    PlatformServiceImpl.open_path(std::path::Path::new(&r.page), false);
                }
            }
            Message::SearchCopyLink(i) => {
                if let Some(link) = self.tsearch.results.get(i).map(|r| r.link.clone()) {
                    self.set_note("Download link copied");
                    return iced::clipboard::write(link);
                }
            }
            Message::PluginsCheckUpdates => {
                self.set_note("Checking search plugins for updates…");
                return Task::perform(async { crate::services::SearchServiceImpl.check_updates().await }, |(u, e)| Message::PluginsUpdated(u, e));
            }
            Message::PluginsUpdated(updated, errors) => {
                self.set_note(match (updated.is_empty(), errors.is_empty()) {
                    (true, true) => "All search plugins are up to date".to_string(),
                    (true, false) => "Some search plugins couldn't be checked".to_string(),
                    _ => format!("Updated: {}", updated.join(", ")),
                });
                self.tsearch.errors = errors;
            }
            Message::SearchCategoryPicked(c) => self.tsearch.category = c,
            Message::SearchPluginPicked(p) => self.tsearch.plugin_choice = p,
            Message::OpenAddPlugin => {
                self.close_overlays();
                self.tsearch.plugin_note = None;
                self.tsearch.show_link_input = false;
                self.dialog = Some(Dialog::AddSearchPlugin);
            }
            Message::PluginUrl(v) => self.tsearch.plugin_url = v,
            Message::PluginSetting(id, name, value) => {
                if let Err(e) = crate::services::SearchServiceImpl.set_setting(&id, &name, &value) {
                    self.set_note(format!("Couldn't save the plugin setting: {}", e));
                }
            }
            Message::PluginInstallUrl => {
                let url = self.tsearch.plugin_url.trim().to_string();
                self.tsearch.plugin_note = Some("Downloading…".into());
                return Task::perform(async move { crate::services::SearchServiceImpl.install_from_url(&url).await }, Message::PluginInstalled);
            }
            Message::PluginInstallReady(i) => {
                if let Some((id, _, json)) = crate::services::READY_PLUGINS.get(i) {
                    let done = crate::services::SearchServiceImpl.install(id, json);
                    return self.update_inner(Message::PluginInstalled(done));
                }
            }
            Message::PluginCatalog(Ok(all)) => {
                self.tsearch.listed = all.into_iter().filter(|c| !crate::services::READY_PLUGINS.iter().any(|(id, _, _)| c.id == *id)).collect();
            }
            // Offline, for example: the plugins the app carries are still there.
            Message::PluginCatalog(Err(e)) => tracing::info!("Plugin list not read: {e}"),
            Message::PluginInstallListed(i) => {
                if let Some(plugin) = self.tsearch.listed.get(i).cloned() {
                    self.tsearch.plugin_note = Some("Downloading…".into());
                    return Task::perform(async move { crate::services::SearchServiceImpl.install_listed(&plugin).await }, Message::PluginInstalled);
                }
            }
            Message::PluginInstallFile => {
                return Task::perform(
                    async {
                        let f = rfd::AsyncFileDialog::new().add_filter("Search plugin", &["json"]).pick_file().await.ok_or_else(String::new)?;
                        let text = tokio::fs::read_to_string(f.path()).await.map_err(|e| e.to_string())?;
                        crate::services::SearchServiceImpl.install(&f.file_name(), &text)
                    },
                    Message::PluginInstalled,
                );
            }
            Message::PluginInstalled(Ok(name)) => {
                self.tsearch.plugin_url.clear();
                self.tsearch.plugin_note = Some(format!("Installed: {}", name));
                // The Plugins window stays open, to install more.
                if matches!(self.dialog, Some(Dialog::AddSearchPlugin)) {
                    self.dialog = Some(Dialog::SearchPlugins);
                }
                self.set_note(format!("Plugin '{}' installed", name));
            }
            Message::PluginInstalled(Err(e)) => {
                // An empty error means the file picker was closed.
                self.tsearch.plugin_note = (!e.is_empty()).then(|| format!("Not added: {}", e));
            }
            Message::PluginRemove(id) => {
                crate::services::SearchServiceImpl.remove(&id);
                let mut s = self.queue_manager.torrent_settings();
                s.disabled_search_plugins.retain(|d| d != &id);
                let _ = self.queue_manager.update_torrent_settings(s);
            }
            Message::PluginEnabled(id, on) => {
                let mut s = self.queue_manager.torrent_settings();
                s.disabled_search_plugins.retain(|d| d != &id);
                if !on {
                    s.disabled_search_plugins.push(id);
                }
                let _ = self.queue_manager.update_torrent_settings(s);
            }
            Message::SelectTag(t) => {
                self.filter = Filter::All;
                self.tag_filter = Some(t);
                self.close_overlays();
            }
            Message::OpenEditTags => {
                self.close_overlays();
                if !self.selected.is_empty() {
                    // Start from the tags all selected items share.
                    let ids = self.selected.clone();
                    let mut common = self.queue_manager.tags_of(ids[0]);
                    common.retain(|t| ids.iter().all(|id| self.queue_manager.has_tag(*id, t)));
                    self.tags_input = common.join(", ");
                    self.dialog = Some(Dialog::EditTags(ids));
                }
            }
            Message::TagsInput(v) => self.tags_input = v,
            Message::SaveTags => {
                if let Some(Dialog::EditTags(ids)) = self.dialog.take() {
                    let new_tags = crate::model::TagItem::parse(&self.tags_input);
                    for id in &ids {
                        self.queue_manager.set_tags(*id, new_tags.clone());
                    }
                    if let Some(t) = &self.tag_filter {
                        if !self.queue_manager.tag_counts().iter().any(|(n, _)| n == t) {
                            self.tag_filter = None;
                        }
                    }
                    self.set_note(if new_tags.is_empty() {
                        format!("Tags cleared on {} item(s)", ids.len())
                    } else {
                        format!("Tagged {} item(s): {}", ids.len(), new_tags.join(", "))
                    });
                }
            }
            Message::SelectFilter(f) => {
                self.tag_filter = None;
                self.category_filter = None;
                self.filter = f;
                self.close_overlays();
            }
            Message::ToggleAllExpanded => self.all_expanded = !self.all_expanded,
            Message::SearchChanged(q) => self.search = q,
            Message::FocusSearch => {
                self.close_overlays();
                return text_input::focus(search_input_id());
            }
            Message::RowPressed(id) => {
                self.close_overlays();
                self.select_row(id);
                let is_double = matches!(self.last_click, Some((last, at)) if last == id && at.elapsed() < DOUBLE_CLICK);
                if is_double && !self.modifiers.control() && !self.modifiers.shift() {
                    self.last_click = None;
                    if self.queue_manager.is_torrent(id) {
                        return self.update_inner(Message::OpenTorrentDetails(id, TorrentTab::General));
                    }
                    self.dialog = Some(Dialog::Properties(id));
                } else {
                    self.last_click = Some((id, Instant::now()));
                }
            }
            Message::SelectAll => {
                self.close_overlays();
                self.selected = self.visible().iter().map(|d| d.id).collect();
            }
            Message::RowRightPressed(id) => {
                self.menu = None;
                if !self.selected.contains(&id) {
                    self.selected = vec![id];
                    self.anchor = Some(id);
                }
                self.context_menu = Some(self.cursor);
            }
            Message::SortBy(col) => {
                if self.prefs.sort == col {
                    self.prefs.sort_descending = !self.prefs.sort_descending;
                } else {
                    self.prefs.sort = col;
                    self.prefs.sort_descending = matches!(
                        col,
                        Column::Size | Column::Downloaded | Column::Progress | Column::TransferRate | Column::LastTry | Column::Added
                    );
                }
                self.prefs.save();
            }

            Message::OpenMenu(kind) => {
                self.context_menu = None;
                self.menu = if self.menu == Some(kind) { None } else { Some(kind) };
            }
            Message::CloseMenus => self.close_overlays(),

            Message::ResumeSelected => {
                self.close_overlays();
                let ids: Vec<DownloadId> = self
                    .selected_snaps()
                    .iter()
                    .filter(|d| d.status != DownloadStatus::Completed && d.status != DownloadStatus::Downloading)
                    .map(|d| d.id)
                    .collect();
                for id in &ids {
                    self.queue_manager.resume_download(*id);
                }
                self.set_note(format!("Resumed {} download(s)", ids.len()));
            }
            Message::PauseSelected => {
                self.close_overlays();
                let ids: Vec<DownloadId> = self
                    .selected_snaps()
                    .iter()
                    .filter(|d| d.status == DownloadStatus::Downloading)
                    .map(|d| d.id)
                    .collect();
                for id in &ids {
                    self.queue_manager.pause_download(*id);
                }
                self.set_note(format!("Paused {} download(s)", ids.len()));
            }
            Message::ResumeAll => {
                self.close_overlays();
                self.queue_manager.resume_all();
                self.set_note("Resumed all unfinished downloads");
            }
            Message::PauseAll => {
                self.close_overlays();
                self.queue_manager.pause_all();
                self.set_note("Paused all downloads");
            }
            Message::RequestDeleteSelected => {
                self.close_overlays();
                if !self.selected.is_empty() {
                    self.delete_with_file = false;
                    self.delete_dont_ask = false;
                    self.dialog = Some(Dialog::ConfirmDelete(self.selected.clone()));
                    if !self.prefs.confirm_remove {
                        return self.update(Message::ConfirmDelete);
                    }
                }
            }
            Message::RequestDeleteCompleted => {
                self.close_overlays();
                let ids: Vec<DownloadId> = self
                    .downloads
                    .iter()
                    .filter(|d| d.status == DownloadStatus::Completed)
                    .map(|d| d.id)
                    .collect();
                if ids.is_empty() {
                    self.set_note("No completed downloads to remove");
                } else {
                    self.delete_with_file = false;
                    self.dialog = Some(Dialog::ConfirmDelete(ids));
                }
            }
            Message::DeleteWithFile(b) => self.delete_with_file = b,
            Message::ConfirmDelete => {
                if self.delete_dont_ask {
                    self.prefs.confirm_remove = false;
                    self.prefs.save();
                }
                if let Some(Dialog::ConfirmDelete(ids)) = self.dialog.take() {
                    for id in &ids {
                        self.queue_manager.delete_download(*id, self.delete_with_file);
                    }
                    self.downloads.retain(|d| !ids.contains(&d.id));
                    self.meta.retain(|id, _| !ids.contains(id));
                    self.selected.retain(|id| !ids.contains(id));
                    self.set_note(format!(
                        "Removed {} item(s){}",
                        ids.len(),
                        if self.delete_with_file { " and their files" } else { "" }
                    ));
                }
            }
            Message::OpenFile => {
                self.close_overlays();
                if let Some(Dialog::Complete(id) | Dialog::Properties(id)) = self.dialog {
                    self.selected = vec![id];
                }
                if let Some(d) = self.selected_snaps().first() {
                    let path = d.destination.clone();
                    if d.status == DownloadStatus::Completed && std::path::Path::new(&path).exists() {
                        open_path(&path, false);
                    } else {
                        self.set_note("The file isn't finished yet");
                    }
                }
            }
            Message::OpenFolder => {
                self.close_overlays();
                if let Some(Dialog::Complete(id) | Dialog::Properties(id)) = self.dialog {
                    self.selected = vec![id];
                }
                if let Some(d) = self.selected_snaps().first() {
                    let path = d.destination.clone();
                    open_path(&path, true);
                }
            }
            Message::CopyUrls => {
                self.close_overlays();
                let urls: Vec<String> = self.selected_snaps().iter().map(|d| d.url.clone()).collect();
                if !urls.is_empty() {
                    self.set_note(format!("Copied {} address(es)", urls.len()));
                    return iced::clipboard::write(urls.join("\n"));
                }
            }
            Message::PauseOne(id) => self.queue_manager.pause_download(id),
            Message::ResumeOne(id) => self.queue_manager.resume_download(id),
            Message::RemoveOne(id) => {
                self.delete_with_file = false;
                self.delete_dont_ask = false;
                self.dialog = Some(Dialog::ConfirmDelete(vec![id]));
            }
            Message::ShowProperties => {
                self.close_overlays();
                if let Some(id) = self.selected.first().copied() {
                    if self.queue_manager.is_torrent(id) {
                        return self.update_inner(Message::OpenTorrentDetails(id, TorrentTab::General));
                    }
                    self.dialog = Some(Dialog::Properties(id));
                }
            }

            Message::ToggleColumn(c) => {
                self.prefs.toggle_column(c);
                self.prefs.save();
            }
            Message::ToggleCategories => {
                self.prefs.show_categories = !self.prefs.show_categories;
                self.prefs.save();
                self.close_overlays();
            }
            Message::ToggleDetails => {
                self.prefs.show_details = !self.prefs.show_details;
                self.prefs.save();
                self.close_overlays();
            }
            Message::SetTheme(mode) => {
                self.prefs.theme = mode;
                self.apply_theme();
                self.prefs.save();
                self.close_overlays();
            }
            Message::SetDetailsTab(t) => self.details_tab = t,

            Message::OpenAddDialog => {
                self.close_overlays();
                self.add = AddForm {
                    start_now: true,
                    category_subfolder: self.prefs.category_subfolders,
                    ..AddForm::default()
                };
                self.refresh_add_suggestions();
                self.dialog = Some(Dialog::AddUrl);
                // Like most download managers: prefill from the clipboard when it holds a link.
                return Task::batch([
                    iced::clipboard::read().map(Message::ClipboardForAdd),
                    text_input::focus(add_url_input_id()),
                ]);
            }
            Message::ClipboardForAdd(clip) => {
                if self.dialog == Some(Dialog::AddUrl) && self.add.url.trim().is_empty() {
                    if let Some(link) = clip.as_deref().map(format::extract_links).and_then(|l| l.into_iter().next()) {
                        self.add.url = link;
                        self.refresh_add_suggestions();
                    }
                }
            }
            Message::PasteIntoAdd => {
                return iced::clipboard::read().map(|clip| {
                    Message::AddUrlChanged(
                        clip.as_deref()
                            .map(format::extract_links)
                            .and_then(|l| l.into_iter().next())
                            .unwrap_or_default(),
                    )
                });
            }
            Message::AddChecksum(v) => self.add.checksum = v,
            Message::AddMirrors(v) => self.add.mirrors = v,
            Message::AddReferer(v) => self.add.referer = v,
            Message::ShowSha256(id) => {
                if let Some(d) = self.find(id) {
                    let path = PathBuf::from(&d.destination);
                    self.set_note("Computing SHA-256…");
                    return Task::perform(
                        async move {
                            tokio::task::spawn_blocking(move || crate::utils::file_checksum(&path, "SHA-256").map_err(|e| e.to_string()))
                                .await
                                .unwrap_or_else(|e| Err(e.to_string()))
                        },
                        move |r| Message::Sha256Ready(id, r),
                    );
                }
            }
            Message::Sha256Ready(_, Ok(hash)) => {
                self.set_note(format!("SHA-256: {} (copied)", hash));
                return iced::clipboard::write(hash);
            }
            Message::Sha256Ready(_, Err(e)) => self.set_note(format!("Couldn't hash the file: {}", e)),
            Message::AddUrlChanged(u) => {
                self.add.url = u;
                self.add.error = None;
                self.refresh_add_suggestions();
            }
            Message::AddFilenameChanged(f) => {
                self.add.filename = f;
                self.add.filename_edited = true;
                if !self.add.folder_edited {
                    let name = self.add.filename.clone();
                    self.add.folder = self.default_folder_for(&name, self.add.category_subfolder);
                }
            }
            Message::AddFolderChanged(f) => {
                self.add.folder = f;
                self.add.folder_edited = true;
            }
            Message::AddStartNow(b) => self.add.start_now = b,
            Message::AddCategoryPicked(c) => {
                self.add.category = Some(c);
                self.add.category_subfolder = true;
                self.add.folder_edited = false;
                self.refresh_add_suggestions();
            }
            Message::AddLater => {
                self.add.start_now = false;
                let t = self.update_inner(Message::SubmitAdd);
                self.add.start_now = true;
                return t;
            }
            Message::ToggleProgressDetails => {
                self.prefs.progress_details = !self.prefs.progress_details;
                self.prefs.save();
            }
            Message::DeleteDontAsk(b) => self.delete_dont_ask = b,
            Message::CompleteDontShow(b) => self.complete_dont_show = b,
            Message::AddCategorySubfolder(b) => {
                self.add.category_subfolder = b;
                self.add.folder_edited = false;
                self.refresh_add_suggestions();
            }
            Message::SubmitAdd => {
                let url = self.add.url.trim().to_string();
                if !format::is_supported_link(&url) {
                    self.add.error = Some("Enter an http(s):// address or a magnet: link.".into());
                    return Task::none();
                }
                let name = self.add.filename.trim().to_string();
                if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) {
                    self.add.error = Some("The file name can't contain \\ / : * ? \" < > |".into());
                    return Task::none();
                }
                let folder = self.add.folder.trim().to_string();
                if folder.is_empty() {
                    self.add.error = Some("Choose a folder to save to.".into());
                    return Task::none();
                }
                let checksum = self.add.checksum.trim().to_string();
                if !checksum.is_empty() && crate::utils::parse_checksum(&checksum).is_none() {
                    self.add.error = Some("The checksum must be an MD5 (32), SHA-1 (40) or SHA-256 (64) hex value.".into());
                    return Task::none();
                }
                let (mirrors, bad) = crate::model::MirrorItem::parse(&self.add.mirrors, &url);
                if !bad.is_empty() {
                    self.add.error = Some(format!("Mirrors must be http(s) addresses: {}", bad.join(", ")));
                    return Task::none();
                }
                let dupe = self.downloads.iter().any(|d| d.url == url);
                let qm = Arc::clone(&self.queue_manager);
                let start = self.add.start_now;
                let override_name = if name.is_empty() { None } else { Some(name) };
                let url_for_task = url.clone();
                self.remember_folder(&folder);
                let referer = self.add.referer.trim().to_string();
                let request = crate::services::RequestDetails { referer: (!referer.is_empty()).then_some(referer), cookies: None };
                crate::services::spawn(async move {
                    match qm.add_download_with(&url_for_task, Some(PathBuf::from(folder)), override_name, start, request).await {
                        Ok(id) => {
                            if !checksum.is_empty() {
                                qm.set_expected_checksum(id, &checksum);
                            }
                            if !mirrors.is_empty() {
                                qm.set_mirrors(id, mirrors);
                            }
                        }
                        Err(e) => tracing::warn!("Adding download {} failed: {}", url_for_task, e),
                    }
                });
                self.dialog = None;
                self.set_note(if dupe {
                    "Added (this address was already in the list)".to_string()
                } else if start {
                    "Download started".to_string()
                } else {
                    "Added to the list".to_string()
                });
            }

            Message::OpenBatchDialog => {
                self.close_overlays();
                self.batch = text_editor::Content::new();
                self.dialog = Some(Dialog::Batch);
            }
            Message::BatchFromClipboard => {
                self.close_overlays();
                return iced::clipboard::read().map(Message::ClipboardForBatch);
            }
            Message::ClipboardForBatch(clip) => {
                let links = clip.as_deref().map(format::extract_links).unwrap_or_default();
                if links.is_empty() {
                    self.set_note("The clipboard has no http(s) or magnet links");
                } else {
                    self.batch = text_editor::Content::with_text(&links.join("\n"));
                    self.dialog = Some(Dialog::Batch);
                }
            }
            Message::BatchAction(action) => self.batch.perform(action),
            Message::BatchStartNow(b) => self.batch_start_now = b,
            Message::SubmitBatch => {
                // Numbered ranges like file[1-20].zip become one link per number.
                let links: Vec<String> = format::extract_links(&self.batch.text())
                    .iter()
                    .flat_map(|l| format::expand_pattern(l))
                    .collect();
                if links.is_empty() {
                    return Task::none();
                }
                let qm = Arc::clone(&self.queue_manager);
                let start = self.batch_start_now;
                let n = links.len();
                let naming = (self.batch_prefix.clone(), self.batch_suffix.clone(), self.batch_numbered, self.batch_keep_name);
                crate::services::spawn(async move {
                    let width = n.to_string().len().max(2);
                    for (i, link) in links.into_iter().enumerate() {
                        let name = format::batch_name(&link, i + 1, width, &naming.0, &naming.1, naming.2, naming.3);
                        if let Err(e) = qm.add_download_as(&link, None, name, start).await {
                            tracing::warn!("Adding download {} failed: {}", link, e);
                        }
                    }
                });
                self.dialog = None;
                self.set_note(format!("Added {} download(s)", n));
            }

            Message::OpenOptions => {
                self.close_overlays();
                let s = &self.settings;
                self.options = OptionsDraft {
                    download_dir: s.download_dir.clone(),
                    max_concurrent: s.max_concurrent_downloads.to_string(),
                    max_segments: s.max_segments.to_string(),
                    max_retries: s.max_retries.to_string(),
                    speed_limit: s.speed_limit_k_bps.to_string(),
                    speed_mode: s.speed_mode,
                    if_file_exists: s.if_file_exists,
                    add_date_to_names: s.add_date_to_names,
                    user_agent: s.user_agent.clone(),
                    proxy_mode: s.proxy.mode,
                    proxy_host: s.proxy.host.clone(),
                    proxy_port: if s.proxy.port == 0 { String::new() } else { s.proxy.port.to_string() },
                    proxy_user: s.proxy.username.clone(),
                    proxy_password: String::new(),
                    proxy_bypass: s.proxy.bypass.clone(),
                    logins: s.site_logins.iter().map(|l| (l.site.clone(), l.username.clone(), String::new())).collect(),
                    removed_logins: Vec::new(),
                    login_site: String::new(),
                    login_user: String::new(),
                    login_pass: String::new(),
                    scheduler: s.scheduler.clone(),
                    rss: s.rss.clone(),
                    rss_refresh: s.rss.refresh_minutes.to_string(),
                    rss_new_url: String::new(),
                    rss_new_contains: String::new(),
                    rss_new_not: String::new(),
                    web_ui: s.web_ui.clone(),
                    web_port: s.web_ui.port.to_string(),
                    web_password: String::new(),
                    category_folders: crate::utils::file_category::FileCategory::ALL
                        .iter()
                        .map(|c| (c.label(), s.category_folders.get(c.label()).cloned().unwrap_or_default()))
                        .collect(),
                    move_finished_to: s.automation.move_finished_to.clone(),
                    run_on_finish: s.automation.run_on_finish.clone(),
                    keep_streams_as_ts: s.automation.keep_streams_as_ts,
                    run_on_finish_args: if s.automation.run_on_finish_args.is_empty() { "\"%f\"".into() } else { s.automation.run_on_finish_args.clone() },
                    remove_after_days: s.automation.remove_finished_after_days.to_string(),
                    sounds: s.sounds.clone(),
                    antivirus: s.antivirus.clone(),
                    quota_enabled: s.quota.enabled,
                    quota_mb: s.quota.megabytes.to_string(),
                    quota_hours: s.quota.hours.to_string(),
                    server_limits: s.server_limits.iter().map(|l| (l.pattern.clone(), l.max_connections.to_string())).collect(),
                    limit_pattern: String::new(),
                    limit_max: "2".into(),
                    theme: self.prefs.theme,
                    accent: self.prefs.accent,
                    category_subfolders: self.prefs.category_subfolders,
                    show_progress_on_start: self.prefs.show_progress_on_start,
                    open_folder_when_done: self.prefs.open_folder_when_done,
                    confirm_remove: self.prefs.confirm_remove,
                    start_with_windows: PlatformServiceImpl.autostart_enabled(),
                    close_to_tray: self.prefs.close_to_tray,
                    start_minimized: self.prefs.start_minimized,
                    check_updates: self.prefs.check_updates,
                    show_complete_dialog: self.prefs.show_complete_dialog,
                    monitor_clipboard: self.prefs.monitor_clipboard,
                    error: None,
                };
                self.torrent_draft = TorrentDraft::from_settings(self.queue_manager.torrent_settings());
                self.dialog = Some(Dialog::Options);
            }
            Message::OptTorrent(m) => self.torrent_draft.apply(m),
            Message::OpenTorrentSettings => {
                let t = self.update_inner(Message::OpenOptions);
                self.options_tab = OptionsTab::Torrent;
                return t;
            }
            Message::OpenAppearance => {
                let t = self.update_inner(Message::OpenOptions);
                self.options_tab = OptionsTab::Appearance;
                return t;
            }
            Message::SetOptionsTab(t) => self.options_tab = t,
            Message::OptDownloadDir(v) => self.options.download_dir = v,
            Message::OptConcurrent(v) => self.options.max_concurrent = v,
            Message::OptSegments(v) => self.options.max_segments = v,
            Message::OptRetries(v) => self.options.max_retries = v,
            Message::OptSpeedLimit(v) => self.options.speed_limit = v,
            Message::OptSpeedMode(m) => self.options.speed_mode = m,
            Message::OptUserAgent(v) => self.options.user_agent = v,
            Message::SchedEnabled(b) => self.options.scheduler.enabled = b,
            Message::RssEnabled(b) => self.options.rss.enabled = b,
            Message::WebEnabled(b) => self.options.web_ui.enabled = b,
            Message::WebAllowLan(b) => self.options.web_ui.allow_lan = b,
            Message::WebPort(v) => self.options.web_port = v,
            Message::WebUser(v) => self.options.web_ui.username = v,
            Message::WebPassword(v) => self.options.web_password = v,
            Message::OpenWebUi => {
                if let Some(addr) = WebUiServiceImpl::global().address() {
                    PlatformServiceImpl.open_path(std::path::Path::new(&addr), false);
                }
            }
            Message::RssRefresh(v) => self.options.rss_refresh = v,
            Message::RssNewUrl(v) => self.options.rss_new_url = v,
            Message::RssNewContains(v) => self.options.rss_new_contains = v,
            Message::RssNewNot(v) => self.options.rss_new_not = v,
            Message::RssAdd => {
                let url = self.options.rss_new_url.trim().to_string();
                if !(url.starts_with("http://") || url.starts_with("https://")) {
                    self.options.error = Some("Enter the feed's http(s) address.".into());
                } else {
                    self.options.rss.feeds.retain(|f| f.url != url);
                    self.options.rss.feeds.push(crate::config::RssFeed {
                        url,
                        must_contain: self.options.rss_new_contains.trim().to_string(),
                        must_not_contain: self.options.rss_new_not.trim().to_string(),
                    });
                    self.options.rss_new_url.clear();
                    self.options.rss_new_contains.clear();
                    self.options.rss_new_not.clear();
                    self.options.error = None;
                }
            }
            Message::RssRemove(i) => {
                if i < self.options.rss.feeds.len() {
                    self.options.rss.feeds.remove(i);
                }
            }
            Message::RssCheckNow => {
                let qm = Arc::clone(&self.queue_manager);
                crate::services::spawn(async move { qm.check_feeds().await });
                self.set_note("Checking RSS feeds…");
            }
            Message::OptCategoryFolder(i, v) => {
                if let Some(e) = self.options.category_folders.get_mut(i) {
                    e.1 = v;
                }
            }
            Message::OptMoveFinishedTo(v) => self.options.move_finished_to = v,
            Message::OptRunOnFinish(v) => self.options.run_on_finish = v,
            Message::OptKeepTs(b) => self.options.keep_streams_as_ts = b,
            Message::OptRunOnFinishArgs(v) => self.options.run_on_finish_args = v,
            Message::OpenStatistics => {
                self.close_overlays();
                self.dialog = Some(Dialog::Statistics);
            }
            Message::ExportList | Message::ExportSettings => {
                self.close_overlays();
                let list = matches!(message, Message::ExportList);
                let name = if list { "downloads.json" } else { "ride-settings.json" };
                return Task::perform(
                    async move {
                        rfd::AsyncFileDialog::new()
                            .set_file_name(name)
                            .add_filter("JSON", &["json"])
                            .save_file()
                            .await
                            .map(|f| f.path().to_path_buf())
                    },
                    move |p| if list { Message::ExportListTo(p) } else { Message::ExportSettingsTo(p) },
                );
            }
            Message::ImportList | Message::ImportSettings => {
                self.close_overlays();
                let list = matches!(message, Message::ImportList);
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new().add_filter("JSON", &["json"]).pick_file().await.map(|f| f.path().to_path_buf())
                    },
                    move |p| if list { Message::ImportListFrom(p) } else { Message::ImportSettingsFrom(p) },
                );
            }
            Message::ExportListTo(Some(path)) => {
                let items: Vec<ExportedDownload> = self
                    .downloads
                    .iter()
                    .map(|d| ExportedDownload {
                        url: d.url.clone(),
                        filename: d.filename.clone(),
                        destination: d.destination.clone(),
                        status: d.status.to_string(),
                        total_bytes: d.total_bytes,
                    })
                    .collect();
                let n = items.len();
                match serde_json::to_string_pretty(&items).map_err(|e| e.to_string()).and_then(|j| std::fs::write(&path, j).map_err(|e| e.to_string())) {
                    Ok(()) => self.set_note(format!("Exported {} downloads to {}", n, path.display())),
                    Err(e) => self.set_note(format!("Couldn't export: {}", e)),
                }
            }
            Message::ImportListFrom(Some(path)) => {
                let parsed: Result<Vec<ExportedDownload>, String> = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()));
                match parsed {
                    Ok(items) => {
                        let known: std::collections::HashSet<String> = self.downloads.iter().map(|d| d.url.clone()).collect();
                        let new: Vec<ExportedDownload> = items.into_iter().filter(|i| !i.url.is_empty() && !known.contains(&i.url)).collect();
                        let n = new.len();
                        let qm = Arc::clone(&self.queue_manager);
                        crate::services::spawn(async move {
                            for i in new {
                                let dir = std::path::Path::new(&i.destination).parent().map(|p| p.to_path_buf());
                                // Imported downloads wait; the user starts them.
                                let _ = qm.add_download(&i.url, dir, false).await;
                            }
                        });
                        self.set_note(format!("Importing {} downloads (already listed ones are skipped)", n));
                    }
                    Err(e) => self.set_note(format!("Couldn't read that file: {}", e)),
                }
            }
            Message::ExportSettingsTo(Some(path)) => {
                let bundle = SettingsBundle {
                    settings: self.settings.clone(),
                    ui: self.prefs.clone(),
                    torrent: self.queue_manager.torrent_settings(),
                };
                match serde_json::to_string_pretty(&bundle).map_err(|e| e.to_string()).and_then(|j| std::fs::write(&path, j).map_err(|e| e.to_string())) {
                    Ok(()) => self.set_note(format!("Settings exported to {} (passwords are not included)", path.display())),
                    Err(e) => self.set_note(format!("Couldn't export settings: {}", e)),
                }
            }
            Message::ImportSettingsFrom(Some(path)) => {
                let parsed: Result<SettingsBundle, String> = std::fs::read_to_string(&path)
                    .map_err(|e| e.to_string())
                    .and_then(|s| serde_json::from_str(&s).map_err(|e| e.to_string()));
                match parsed {
                    Ok(b) => {
                        let mut s = b.settings;
                        s.normalize();
                        let to_save = s.clone();
                        if let Err(e) = Config::load().update(|x| *x = to_save) {
                            self.set_note(format!("Couldn't apply the settings: {}", e));
                        } else if let Err(e) = self.queue_manager.update_torrent_settings(b.torrent) {
                            self.set_note(format!("Couldn't apply torrent settings: {}", e));
                        } else {
                            self.queue_manager.update_settings(s.clone());
                            self.settings = s;
                            self.prefs = b.ui;
                            self.prefs.save();
                            self.set_note("Settings imported");
                        }
                    }
                    Err(e) => self.set_note(format!("Couldn't read that file: {}", e)),
                }
            }
            Message::ExportListTo(None) | Message::ImportListFrom(None) | Message::ExportSettingsTo(None) | Message::ImportSettingsFrom(None) => {}
            Message::OptRemoveAfterDays(v) => self.options.remove_after_days = v,
            Message::OptSoundsEnabled(b) => self.options.sounds.enabled = b,
            Message::OptSoundFile(k, v) => match k {
                0 => self.options.sounds.on_complete = v,
                1 => self.options.sounds.on_error = v,
                _ => self.options.sounds.on_all_done = v,
            },
            Message::TestSound(k) => {
                let s = &self.options.sounds;
                let f = match k {
                    0 => &s.on_complete,
                    1 => &s.on_error,
                    _ => &s.on_all_done,
                };
                PlatformServiceImpl.play_sound(f);
            }
            Message::OptAvEnabled(b) => self.options.antivirus.enabled = b,
            Message::OptAvProgram(v) => self.options.antivirus.program = v,
            Message::OptAvArgs(v) => self.options.antivirus.arguments = v,
            Message::OptQuotaEnabled(b) => self.options.quota_enabled = b,
            Message::OptQuotaMb(v) => self.options.quota_mb = v,
            Message::OptQuotaHours(v) => self.options.quota_hours = v,
            Message::LimitPattern(v) => self.options.limit_pattern = v,
            Message::LimitMax(v) => self.options.limit_max = v,
            Message::LimitAdd => {
                let pat = self.options.limit_pattern.trim().to_ascii_lowercase();
                if pat.is_empty() {
                    self.options.error = Some("Type a server, e.g. *.example.com".into());
                } else {
                    self.options.server_limits.retain(|(p, _)| *p != pat);
                    self.options.server_limits.push((pat, self.options.limit_max.trim().to_string()));
                    self.options.limit_pattern.clear();
                    self.options.error = None;
                }
            }
            Message::LimitRemove(i) => {
                if i < self.options.server_limits.len() {
                    self.options.server_limits.remove(i);
                }
            }
            Message::SchedStart(v) => self.options.scheduler.start_at = v,
            Message::SchedStop(v) => self.options.scheduler.stop_at = v,
            Message::SchedDay(i, b) => {
                if let Some(d) = self.options.scheduler.days.get_mut(i) {
                    *d = b;
                }
            }
            Message::SchedWhenDone(w) => self.options.scheduler.when_done = w,
            Message::SchedSpeedEnabled(b) => self.options.scheduler.speed_enabled = b,
            Message::SchedSpeedFrom(v) => self.options.scheduler.speed_from = v,
            Message::SchedSpeedTo(v) => self.options.scheduler.speed_to = v,
            Message::SchedSpeedDay(i, b) => {
                if let Some(d) = self.options.scheduler.speed_days.get_mut(i) {
                    *d = b;
                }
            }
            Message::SchedSpeedMode(m) => self.options.scheduler.speed_mode = m,
            Message::OpenScheduler => {
                let t = self.update(Message::OpenOptions);
                self.options_tab = OptionsTab::Scheduler;
                return t;
            }
            Message::AddTorrentFile => {
                self.close_overlays();
                if !crate::services::TorrentServiceImpl::available() {
                    self.set_note(torrent_unavailable_note());
                    return Task::none();
                }
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Add torrent")
                            .add_filter("Torrent files", &["torrent"])
                            .pick_file()
                            .await
                            .map(|f| f.path().to_path_buf())
                    },
                    Message::TorrentFilePicked,
                );
            }
            Message::TorrentFilePicked(Some(file)) => {
                let qm = Arc::clone(&self.queue_manager);
                let path = file.to_string_lossy().into_owned();
                let name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.set_note(format!("Adding torrent {}…", name));
                let job = crate::services::spawn(async move {
                    match qm.add_download(&path, None, true).await {
                        Ok(_) => Ok(name),
                        Err(e) => {
                            tracing::warn!("Couldn't add torrent {}: {}", path, e);
                            Err(format!("Couldn't add torrent {}: {}", name, e))
                        }
                    }
                });
                return Task::perform(
                    async move { job.await.unwrap_or_else(|e| Err(format!("Couldn't add torrent: {}", e))) },
                    Message::TorrentFileAdded,
                );
            }
            Message::TorrentFilePicked(None) => {}
            Message::TorrentFileAdded(Ok(name)) => self.set_note(format!("Added torrent {}", name)),
            Message::TorrentFileAdded(Err(e)) => self.set_note(e),
            Message::ToggleTorrentDropdown => {
                let open = !self.torrent_dropdown;
                self.close_overlays();
                self.torrent_dropdown = open;
            }
            Message::OpenAddMagnet => {
                if !crate::services::TorrentServiceImpl::available() {
                    self.close_overlays();
                    self.set_note(torrent_unavailable_note());
                    return Task::none();
                }
                let t = self.update(Message::OpenAddDialog);
                if !self.add.url.trim_start().starts_with("magnet:") {
                    self.add.url = "magnet:?xt=urn:btih:".into();
                }
                return t;
            }
            Message::OptProxyMode(m) => self.options.proxy_mode = m,
            Message::OptProxyHost(v) => self.options.proxy_host = v,
            Message::OptProxyPort(v) => self.options.proxy_port = v,
            Message::OptProxyUser(v) => self.options.proxy_user = v,
            Message::OptProxyPassword(v) => self.options.proxy_password = v,
            Message::OptProxyBypass(v) => self.options.proxy_bypass = v,
            Message::LoginSite(v) => self.options.login_site = v,
            Message::LoginUser(v) => self.options.login_user = v,
            Message::LoginPass(v) => self.options.login_pass = v,
            Message::LoginAdd => {
                let site = self.options.login_site.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_string();
                if site.is_empty() || self.options.login_user.trim().is_empty() {
                    self.options.error = Some("Enter a site and a user name.".into());
                } else {
                    self.options.logins.retain(|(s, _, _)| s != &site);
                    self.options.logins.push((site, self.options.login_user.trim().to_string(), self.options.login_pass.clone()));
                    self.options.login_site.clear();
                    self.options.login_user.clear();
                    self.options.login_pass.clear();
                    self.options.error = None;
                }
            }
            Message::LoginRemove(i) => {
                if i < self.options.logins.len() {
                    let (site, _, _) = self.options.logins.remove(i);
                    self.options.removed_logins.push(site);
                }
            }
            Message::OptFileExists(r) => self.options.if_file_exists = r,
            Message::OptAddDate(b) => self.options.add_date_to_names = b,
            Message::SetSpeedMode(mode) => {
                self.close_overlays();
                let mut s = self.settings.clone();
                s.speed_mode = mode;
                let to_save = s.clone();
                if let Err(e) = Config::load().update(|x| *x = to_save) {
                    self.set_note(format!("Couldn't save the speed mode: {}", e));
                } else {
                    self.queue_manager.update_settings(s.clone());
                    self.settings = s;
                    self.set_note(format!("Speed mode: {}", mode));
                }
            }
            Message::SetPriority(prio) => {
                self.close_overlays();
                for id in self.selected.clone() {
                    self.queue_manager.set_priority(id, prio);
                }
                self.set_note(format!("Priority: {}", prio));
            }
            Message::OptTheme(t) => self.options.theme = t,
            Message::OptAccent(c) => self.options.accent = c,
            Message::SetAccent(c) => {
                self.prefs.accent = c;
                self.apply_theme();
                self.prefs.save();
                self.close_overlays();
            }
            Message::OptCategorySubfolders(b) => self.options.category_subfolders = b,
            Message::OptShowProgress(b) => self.options.show_progress_on_start = b,
            Message::OptOpenFolderDone(b) => self.options.open_folder_when_done = b,
            Message::OptConfirmRemove(b) => self.options.confirm_remove = b,
            Message::OptStartWithWindows(b) => self.options.start_with_windows = b,
            Message::OptCloseToTray(b) => self.options.close_to_tray = b,
            Message::OptStartMinimized(b) => self.options.start_minimized = b,
            Message::OptShowComplete(b) => self.options.show_complete_dialog = b,
            Message::OptMonitorClipboard(b) => self.options.monitor_clipboard = b,
            Message::SaveOptions => match self.options_to_settings().and_then(|s| self.torrent_draft.to_settings().map(|t| (s, t))) {
                Ok((new_settings, torrent_settings)) => {
                    // The bridge reads this password when the settings are applied.
                    let tpw = &self.torrent_draft.proxy_password;
                    if !tpw.is_empty() && !torrent_settings.proxy_user.is_empty() {
                        if let Err(e) = SecretServiceImpl.set(crate::config::SECRET_TORRENT_PROXY, &torrent_settings.proxy_user, tpw) {
                            self.options.error = Some(format!("Couldn't store the torrent proxy password: {}", e));
                            return Task::none();
                        }
                    }
                    if let Err(e) = self.queue_manager.update_torrent_settings(torrent_settings) {
                        self.options.error = Some(format!("Couldn't save torrent settings: {}", e));
                        return Task::none();
                    }
                    let to_save = new_settings.clone();
                    if let Err(e) = Config::load().update(|s| *s = to_save) {
                        self.options.error = Some(format!("Couldn't save settings: {}", e));
                        return Task::none();
                    }
                    // Passwords go to the OS keychain only after the settings saved cleanly.
                    let o = &self.options;
                    if !o.proxy_password.is_empty() && !o.proxy_user.trim().is_empty() {
                        if let Err(e) = SecretServiceImpl.set(crate::config::SECRET_PROXY, o.proxy_user.trim(), &o.proxy_password) {
                            self.options.error = Some(format!("Couldn't store the proxy password: {}", e));
                            return Task::none();
                        }
                    }
                    for site in &o.removed_logins {
                        SecretServiceImpl.remove(crate::config::SECRET_SITE_LOGIN, site);
                    }
                    for (site, _, pw) in &o.logins {
                        if !pw.is_empty() {
                            if let Err(e) = SecretServiceImpl.set(crate::config::SECRET_SITE_LOGIN, site, pw) {
                                self.options.error = Some(format!("Couldn't store the password for {}: {}", site, e));
                                return Task::none();
                            }
                        }
                    }
                    if !o.web_password.is_empty() {
                        if let Err(e) = SecretServiceImpl.set(crate::config::SECRET_WEB_UI, &new_settings.web_ui.username, &o.web_password) {
                            self.options.error = Some(format!("Couldn't store the web interface password: {}", e));
                            return Task::none();
                        }
                    }
                    let web_pw = SecretServiceImpl.get(crate::config::SECRET_WEB_UI, &new_settings.web_ui.username);
                    if let Err(e) = WebUiServiceImpl::global().apply(Arc::clone(&self.queue_manager), &new_settings.web_ui, web_pw) {
                        self.options.error = Some(format!("Web interface: {}", e));
                        return Task::none();
                    }
                    self.queue_manager.update_settings(new_settings.clone());
                    self.settings = new_settings;
                    self.prefs.theme = self.options.theme;
                    self.prefs.accent = self.options.accent;
                    self.prefs.category_subfolders = self.options.category_subfolders;
                    self.prefs.show_progress_on_start = self.options.show_progress_on_start;
                    self.prefs.open_folder_when_done = self.options.open_folder_when_done;
                    self.prefs.confirm_remove = self.options.confirm_remove;
                    self.prefs.show_complete_dialog = self.options.show_complete_dialog;
                    self.prefs.close_to_tray = self.options.close_to_tray;
                    self.prefs.start_minimized = self.options.start_minimized;
                    self.prefs.check_updates = self.options.check_updates;
                    if self.options.monitor_clipboard && !self.prefs.monitor_clipboard {
                        self.clip_baseline = false;
                    }
                    self.prefs.monitor_clipboard = self.options.monitor_clipboard;
                    if self.options.start_with_windows != PlatformServiceImpl.autostart_enabled() {
                        if let Err(e) = PlatformServiceImpl.set_autostart(self.options.start_with_windows) {
                            self.options.error = Some(format!("Couldn't change the startup setting: {}", e));
                            return Task::none();
                        }
                    }
                    self.apply_theme();
                    self.prefs.save();
                    self.dialog = None;
                    self.set_note("Options saved");
                }
                Err(e) => self.options.error = Some(e),
            },

            Message::OpenTorrentDetails(id, tab) => {
                self.close_overlays();
                self.selected = vec![id];
                self.torrent_tab = tab;
                self.tracker_input.clear();
                self.torrent_peer.clear();
                self.torrent_move_to.clear();
                self.refresh_torrent_view(id);
                if let Some((_, d)) = &self.torrent_view {
                    self.torrent_dl_limit = d.download_limit_kbps.to_string();
                    self.torrent_ul_limit = d.upload_limit_kbps.to_string();
                }
                self.dialog = Some(Dialog::TorrentDetails(id));
            }
            Message::TorrentTab(t) => self.torrent_tab = t,
            Message::TorrentFilePriority(index, prio) => {
                if let Some(Dialog::TorrentDetails(id)) = self.dialog {
                    self.queue_manager.set_torrent_file_priority(id, index, prio.value());
                    self.refresh_torrent_view(id);
                }
            }
            Message::TorrentAllFiles(on) => {
                if let Some(Dialog::TorrentDetails(id)) = self.dialog {
                    let files: Vec<i32> = self
                        .torrent_view
                        .as_ref()
                        .map(|(_, d)| d.files.iter().map(|f| f.index).collect())
                        .unwrap_or_default();
                    for i in files {
                        self.queue_manager.set_torrent_file_priority(id, i, if on { 4 } else { 0 });
                    }
                    self.refresh_torrent_view(id);
                }
            }
            Message::TorrentLimitDl(v) => self.torrent_dl_limit = v,
            Message::TorrentLimitUl(v) => self.torrent_ul_limit = v,
            Message::TorrentApplyLimits(id) => {
                let parse = |v: &str| v.trim().parse::<u32>().ok().filter(|n| *n <= 10_000_000);
                match (parse(&self.torrent_dl_limit), parse(&self.torrent_ul_limit)) {
                    (Some(d), Some(u)) => {
                        self.queue_manager.set_torrent_limits(id, d, u);
                        self.refresh_torrent_view(id);
                        self.set_note("Torrent speed limits applied");
                    }
                    _ => self.set_note("Limits must be whole numbers of KB/s (0 = no limit)"),
                }
            }
            Message::TorrentForceStart(id) => {
                self.close_overlays();
                self.queue_manager.torrent_force_start(id);
                self.refresh_torrent_view(id);
                self.set_note("Started now (outside the queue)");
            }
            Message::TorrentSuperSeeding(id, on) => {
                self.close_overlays();
                self.queue_manager.set_torrent_super_seeding(id, on);
                self.refresh_torrent_view(id);
            }
            Message::TorrentFirstLast(id, on) => {
                self.close_overlays();
                self.queue_manager.set_torrent_first_last(id, on);
                self.refresh_torrent_view(id);
            }
            Message::TorrentMoveTo(v) => self.torrent_move_to = v,
            Message::TorrentMove(id) => {
                let dir = self.torrent_move_to.trim().to_string();
                if dir.is_empty() {
                    self.set_note("Type the folder to move the files to");
                } else {
                    self.queue_manager.move_torrent(id, std::path::Path::new(&dir));
                    self.torrent_move_to.clear();
                    self.set_note(format!("Moving files to {}", dir));
                }
            }
            Message::BanPeer(addr) => {
                if self.queue_manager.ban_peer(&addr) {
                    self.set_note(format!("Banned {} (Options › Torrent lists banned peers)", addr));
                    if let Some((id, _)) = &self.torrent_view {
                        let id = *id;
                        self.refresh_torrent_view(id);
                    }
                } else {
                    self.set_note(format!("Couldn't read the address {}", addr));
                }
            }
            Message::UnbanPeer(ip) => {
                self.queue_manager.unban_peer(&ip);
                self.set_note(format!("Unbanned {}", ip));
            }
            Message::TorrentPeerInput(v) => self.torrent_peer = v,
            Message::TorrentConnectPeer => {
                if let Some((id, _)) = &self.torrent_view {
                    let id = *id;
                    match parse_peer(&self.torrent_peer) {
                        Some((ip, port)) if self.queue_manager.torrent_connect_peer(id, &ip, port) => {
                            self.set_note(format!("Connecting to {}", self.torrent_peer.trim()));
                            self.torrent_peer.clear();
                        }
                        _ => self.set_note("Type a peer as address:port, e.g. 203.0.113.5:6881"),
                    }
                }
            }
            Message::TorrentSequential(id, on) => {
                self.close_overlays();
                self.queue_manager.set_torrent_sequential(id, on);
                self.refresh_torrent_view(id);
                self.set_note(if on { "Downloading pieces in order" } else { "Downloading rarest pieces first" });
            }
            Message::TorrentRecheck(id) => {
                self.close_overlays();
                self.queue_manager.force_torrent_recheck(id);
                self.set_note("Checking downloaded data…");
            }
            Message::TorrentReannounce(id) => {
                self.close_overlays();
                self.queue_manager.force_torrent_reannounce(id);
                self.set_note("Contacting trackers…");
            }
            Message::TrackerInput(v) => self.tracker_input = v,
            Message::TrackerAdd => {
                let url = self.tracker_input.trim().to_string();
                let valid = ["udp://", "http://", "https://", "wss://"].iter().any(|s| url.starts_with(s));
                if let (true, Some(Dialog::TorrentDetails(id))) = (valid, self.dialog.clone()) {
                    self.queue_manager.add_torrent_tracker(id, &url);
                    self.tracker_input.clear();
                    self.refresh_torrent_view(id);
                    self.set_note("Tracker added");
                } else if !valid {
                    self.set_note("A tracker address starts with udp://, http://, https:// or wss://");
                }
            }
            Message::OpenCreateTorrent => {
                self.close_overlays();
                self.create_form = CreateTorrentForm::default();
                self.dialog = Some(Dialog::CreateTorrent);
            }
            Message::CtSource(v) => {
                if !self.create_form.output_edited {
                    let base = v.trim().trim_end_matches(['\\', '/']);
                    self.create_form.output = if base.is_empty() { String::new() } else { format!("{}.torrent", base) };
                }
                self.create_form.source = v;
                self.create_form.error = None;
            }
            Message::CtOutput(v) => {
                self.create_form.output = v;
                self.create_form.output_edited = true;
            }
            Message::CtTrackers(act) => self.create_form.trackers.perform(act),
            Message::CtWebSeeds(v) => self.create_form.web_seeds = v,
            Message::CtComment(v) => self.create_form.comment = v,
            Message::CtPiece(p) => self.create_form.piece = p,
            Message::CtPrivate(b) => self.create_form.private = b,
            Message::CtSeed(b) => self.create_form.seed = b,
            Message::CtSubmit => {
                let c = &mut self.create_form;
                let source = PathBuf::from(c.source.trim());
                let output = PathBuf::from(c.output.trim());
                if !source.exists() {
                    c.error = Some("That file or folder doesn't exist.".into());
                    return Task::none();
                }
                c.busy = true;
                c.error = None;
                c.done = None;
                let split = |s: &str| s.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect::<Vec<_>>();
                let trackers = split(&c.trackers.text());
                let web_seeds: Vec<String> = c.web_seeds.split_whitespace().map(str::to_string).collect();
                let comment = c.comment.clone();
                let piece = c.piece.kib();
                let private = c.private;
                return Task::perform(
                    async move {
                        let out = output.clone();
                        let job = crate::services::get_runtime().spawn_blocking(move || {
                            crate::services::TorrentServiceImpl::create_torrent_file(
                                &source, &out, &trackers, &web_seeds, &comment, piece, private,
                            )
                        });
                        match job.await {
                            Ok(Ok(())) => Ok(output.to_string_lossy().into_owned()),
                            Ok(Err(e)) => Err(e),
                            Err(e) => Err(e.to_string()),
                        }
                    },
                    Message::CtDone,
                );
            }
            Message::CtDone(result) => {
                self.create_form.busy = false;
                match result {
                    Ok(path) => {
                        self.create_form.done = Some(path.clone());
                        self.set_note(format!("Created {}", path));
                        if self.create_form.seed {
                            let folder = PathBuf::from(self.create_form.source.trim())
                                .parent()
                                .map(|p| p.to_path_buf());
                            let qm = Arc::clone(&self.queue_manager);
                            crate::services::spawn(async move {
                                if let Err(e) = qm.add_download_as(&path, folder, None, true).await {
                                    tracing::warn!("Seeding the new torrent failed: {}", e);
                                }
                            });
                        }
                    }
                    Err(e) => self.create_form.error = Some(e),
                }
            }
            Message::OptCheckUpdates(b) => self.options.check_updates = b,
            Message::OpenExtension => {
                self.close_overlays();
                self.extension = ExtensionState { getting: std::mem::take(&mut self.extension.getting), ..Default::default() };
                self.dialog = Some(Dialog::BrowserExtension);
                return find_browsers_task();
            }
            Message::OpenPlugins => {
                self.close_overlays();
                self.extension = ExtensionState { getting: std::mem::take(&mut self.extension.getting), ..Default::default() };
                self.dialog = Some(Dialog::Plugins);
                self.tsearch.plugin_note = None;
                return Task::batch([
                    find_browsers_task(),
                    find_tools_task(&self.settings, Message::ToolsFound),
                    Task::perform(async { crate::services::SearchServiceImpl.catalog().await }, Message::PluginCatalog),
                ]);
            }
            Message::ToolsFound(found) => self.extension.tools = Some(found),
            Message::GetTool(tool) => {
                if !self.extension.getting.insert(tool) {
                    return Task::none(); // already on its way
                }
                self.set_note(format!("Downloading {}…", tool.name()));
                return Task::perform(async move { crate::services::fetch_tool(tool).await.map(|p| p.display().to_string()) }, move |r| Message::GotTool(tool, r));
            }
            Message::GotTool(tool, result) => {
                self.extension.getting.remove(&tool);
                match result {
                    Ok(path) => {
                        if let Some(have) = &mut self.extension.tools {
                            have.insert(tool);
                        }
                        self.set_note(format!("{} saved to {}", tool.name(), path));
                        if tool == HelperTool::YtDlp {
                            return self.continue_with_yt_dlp();
                        }
                    }
                    Err(e) => self.set_note(format!("Couldn't get {}: {}", tool.name(), e)),
                }
            }
            Message::InstallAllPlugins => {
                let have = crate::services::SearchServiceImpl.installed(&[]);
                let mut failed = Vec::new();
                for (id, _, json) in crate::services::READY_PLUGINS {
                    if !have.iter().any(|p| p.id == id) {
                        if let Err(e) = crate::services::SearchServiceImpl.install(id, json) {
                            failed.push(format!("{}: {}", id, e));
                        }
                    }
                }
                self.set_note(if failed.is_empty() { "Search plugins installed".to_string() } else { format!("Not added: {}", failed.join(", ")) });
                let missing: Vec<HelperTool> = match &self.extension.tools {
                    Some(have) => HelperTool::ALL.into_iter().filter(|t| !have.contains(t)).collect(),
                    None => Vec::new(),
                };
                return Task::batch(missing.into_iter().map(|t| self.update_inner(Message::GetTool(t))).collect::<Vec<_>>());
            }
            Message::ExtensionBrowsers(found) => self.extension.found = Some(found),
            Message::ExtensionFor(browser) => {
                self.dialog = Some(Dialog::BrowserExtension);
                match BrowserExtensionServiceImpl.save(browser) {
                Ok(folder) => {
                    self.extension.error = None;
                    self.extension.chosen = Some((browser, folder));
                    if let Some((_, program)) = self.extension.found.iter().flatten().find(|(b, _)| *b == browser) {
                        PlatformServiceImpl.open_browser(program);
                    }
                    return iced::clipboard::write(browser.extensions_page().to_string());
                }
                Err(e) => self.extension.error = Some(format!("Couldn't save the extension: {}", e)),
                }
            }
            Message::CopyText(text) => return iced::clipboard::write(text),
            Message::ShowFolder(folder) => PlatformServiceImpl.open_path(&folder, false),
            Message::CheckUpdates => {
                self.close_overlays();
                self.set_note("Checking for a newer version…");
                return check_updates_task(true);
            }
            Message::UpdateChecked(asked, result) => match result {
                Ok(Some(r)) => {
                    self.set_note(format!("Version {} is available: Help › Download version {}", r.version, r.version));
                    self.update = Some(r);
                }
                Ok(None) if asked => self.set_note(format!("You have the newest version ({})", crate::config::APP_VERSION)),
                Err(e) if asked => self.set_note(format!("Couldn't check for updates: {}", e)),
                _ => {}
            },
            Message::OpenUpdatePage => {
                self.close_overlays();
                if let Some(r) = &self.update {
                    PlatformServiceImpl.open_path(std::path::Path::new(&r.url), false);
                }
            }
            Message::OpenAbout => {
                self.close_overlays();
                self.dialog = Some(Dialog::About);
            }
            Message::CloseDialog => {
                if matches!(self.dialog, Some(Dialog::Complete(_))) && self.complete_dont_show {
                    self.prefs.show_complete_dialog = false;
                    self.prefs.save();
                }
                self.dialog = None;
                self.close_overlays();
            }
            Message::WindowCloseRequested(id) => {
                tracing::info!("Close requested for window {:?} (close to tray: {})", id, self.prefs.close_to_tray);
                if self.prefs.close_to_tray && self.tray.is_some() {
                    self.close_overlays();
                    self.window_hidden = true;
                    return set_window_hidden(true);
                }
                return self.update_inner(Message::Exit);
            }
            Message::ShowWindow => {
                self.window_hidden = false;
                return set_window_hidden(false);
            }
            Message::Exit => {
                let busy = self.downloads.iter().any(|d| d.status == DownloadStatus::Downloading);
                if busy && self.settings.confirm_exit_downloading && self.dialog != Some(Dialog::ConfirmExit) {
                    self.close_overlays();
                    self.dialog = Some(Dialog::ConfirmExit);
                    // Bring the window back (exit can come from the tray).
                    return self.update_inner(Message::ShowWindow);
                }
                return self.update_inner(Message::ExitNow);
            }
            Message::ExitNow => {
                // Keep torrents' progress for the next start.
                self.queue_manager.save_torrent_state();
                return iced::exit();
            }
        }
        Task::none()
    }

    fn options_to_settings(&self) -> Result<Settings, String> {
        fn parse(label: &str, v: &str, min: u32, max: u32) -> Result<u32, String> {
            match v.trim().parse::<u32>() {
                Ok(n) if (min..=max).contains(&n) => Ok(n),
                _ => Err(format!("{} must be a whole number from {} to {}.", label, min, max)),
            }
        }
        let o = &self.options;
        let dir = o.download_dir.trim();
        if dir.is_empty() {
            return Err("Choose a default download folder.".into());
        }
        let speed = match o.speed_limit.trim() {
            "" => 0,
            v => v
                .parse::<i64>()
                .ok()
                .filter(|n| *n >= 0)
                .ok_or_else(|| "Speed limit must be 0 (unlimited) or a positive number of KB/s.".to_string())?,
        };
        let mut s = self.settings.clone();
        s.download_dir = dir.to_string();
        s.max_concurrent_downloads =
            parse("Simultaneous downloads", &o.max_concurrent, MIN_CONCURRENT_DOWNLOADS, MAX_CONCURRENT_DOWNLOADS)?;
        s.max_segments = parse("Connections per download", &o.max_segments, MIN_SEGMENTS, MAX_SEGMENTS)?;
        s.max_retries = parse("Retries", &o.max_retries, MIN_RETRIES, MAX_RETRIES_LIMIT)?;
        s.speed_limit_k_bps = speed;
        s.speed_mode = o.speed_mode;
        s.if_file_exists = o.if_file_exists;
        s.add_date_to_names = o.add_date_to_names;
        let mut sch = o.scheduler.clone();
        sch.start_at = sch.start_at.trim().to_string();
        sch.stop_at = sch.stop_at.trim().to_string();
        for t in [&sch.start_at, &sch.stop_at] {
            if !t.is_empty() && crate::config::parse_hhmm(t).is_none() {
                return Err(format!("\"{}\" isn't a time. Use HH:MM, for example 02:30.", t));
            }
        }
        sch.speed_from = sch.speed_from.trim().to_string();
        sch.speed_to = sch.speed_to.trim().to_string();
        if sch.speed_enabled && (crate::config::parse_hhmm(&sch.speed_from).is_none() || crate::config::parse_hhmm(&sch.speed_to).is_none()) {
            return Err("Speed window times must be HH:MM, for example 09:00 and 18:00.".into());
        }
        if sch.enabled && sch.start_at.is_empty() && sch.stop_at.is_empty() {
            return Err("Set a start or stop time for the scheduler.".into());
        }
        s.scheduler = sch;
        let mut rss = o.rss.clone();
        rss.refresh_minutes = parse("RSS check interval (minutes)", &o.rss_refresh, 5, 1440)?;
        s.rss = rss;
        let mut web = o.web_ui.clone();
        web.username = web.username.trim().to_string();
        web.port = parse("Web interface port", &o.web_port, 1024, 65535)? as u16;
        if web.enabled {
            if web.username.is_empty() {
                return Err("Set a user name for the web interface.".into());
            }
            let has_saved = SecretServiceImpl.get(crate::config::SECRET_WEB_UI, &web.username).is_some_and(|p| !p.is_empty());
            if o.web_password.is_empty() && !has_saved {
                return Err("Set a password for the web interface.".into());
            }
            if !o.web_password.is_empty() && o.web_password.chars().count() < 8 {
                return Err("Use at least 8 characters for the web interface password.".into());
            }
        }
        s.web_ui = web;
        s.category_folders = o
            .category_folders
            .iter()
            .filter(|(_, f)| !f.trim().is_empty())
            .map(|(c, f)| (c.to_string(), f.trim().to_string()))
            .collect();
        s.automation = crate::config::AutomationSettings {
            run_on_finish: o.run_on_finish.trim().to_string(),
            keep_streams_as_ts: o.keep_streams_as_ts,
            run_on_finish_args: o.run_on_finish_args.trim().to_string(),
            move_finished_to: o.move_finished_to.trim().to_string(),
            remove_finished_after_days: if o.remove_after_days.trim().is_empty() {
                0
            } else {
                parse("Remove finished downloads after (days)", &o.remove_after_days, 0, 3650)?
            },
        };
        s.sounds = o.sounds.clone();
        s.antivirus = o.antivirus.clone();
        if s.antivirus.enabled && s.antivirus.program.trim().is_empty() {
            return Err("Choose the virus scanner program, or turn the scan off.".into());
        }
        s.quota = crate::config::DownloadQuota {
            enabled: o.quota_enabled,
            megabytes: u64::from(parse("Download quota (MB)", &o.quota_mb, 1, 10_000_000)?),
            hours: parse("Quota period (hours)", &o.quota_hours, 1, 720)?,
        };
        s.server_limits = o
            .server_limits
            .iter()
            .map(|(p, m)| -> Result<crate::config::ServerLimit, String> {
                Ok(crate::config::ServerLimit { pattern: p.clone(), max_connections: parse("Connections for a server", m, 1, 32)? })
            })
            .collect::<Result<_, _>>()?;
        s.user_agent = o.user_agent.trim().to_string();
        let port = if o.proxy_port.trim().is_empty() {
            0
        } else {
            o.proxy_port.trim().parse::<u16>().map_err(|_| "Proxy port must be a number from 1 to 65535.".to_string())?
        };
        if matches!(o.proxy_mode, crate::constants::ProxyMode::Http | crate::constants::ProxyMode::Socks5)
            && (o.proxy_host.trim().is_empty() || port == 0)
        {
            return Err("Enter the proxy's address and port.".into());
        }
        s.proxy = crate::config::ProxySettings {
            mode: o.proxy_mode,
            host: o.proxy_host.trim().to_string(),
            port,
            username: o.proxy_user.trim().to_string(),
            bypass: o.proxy_bypass.trim().to_string(),
            pac_url: s.proxy.pac_url.clone(),
        };
        s.site_logins = o
            .logins
            .iter()
            .map(|(site, user, _)| crate::config::SiteLogin { site: site.clone(), username: user.clone() })
            .collect();
        Ok(s)
    }

    /// Click selection: plain click selects one, Ctrl toggles, Shift selects a range.
    fn select_row(&mut self, id: DownloadId) {
        if self.modifiers.shift() {
            if let Some(anchor) = self.anchor {
                let order: Vec<DownloadId> = self.visible().iter().map(|d| d.id).collect();
                if let (Some(a), Some(b)) = (order.iter().position(|x| *x == anchor), order.iter().position(|x| *x == id)) {
                    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
                    self.selected = order[lo..=hi].to_vec();
                    return;
                }
            }
        }
        if self.modifiers.control() {
            if let Some(pos) = self.selected.iter().position(|x| *x == id) {
                self.selected.remove(pos);
            } else {
                self.selected.push(id);
            }
        } else {
            self.selected = vec![id];
        }
        self.anchor = Some(id);
    }

    fn on_key(&mut self, key: Key, mods: Modifiers) -> Task<Message> {
        if let Key::Named(Named::Escape) = key {
            if self.menu.is_some() || self.context_menu.is_some() {
                self.close_overlays();
            } else {
                self.dialog = None;
            }
            return Task::none();
        }
        if let Key::Named(Named::Enter) = key {
            return match self.dialog {
                Some(Dialog::ConfirmDelete(_)) => self.update(Message::ConfirmDelete),
                None if !self.selected.is_empty() => self.update(Message::ShowProperties),
                _ => Task::none(),
            };
        }
        if self.dialog.is_some() {
            return Task::none();
        }
        match key.as_ref() {
            Key::Named(Named::Delete) => self.update(Message::RequestDeleteSelected),
            Key::Character(c) if mods.command() => {
                let c = c.to_ascii_lowercase();
                match c.as_str() {
                    "=" | "+" => return self.update(Message::Zoom(1)),
                    "-" => return self.update(Message::Zoom(-1)),
                    "0" => return self.update(Message::Zoom(0)),
                    _ => {}
                }
                // Options › Advanced › Keyboard shortcuts (Ctrl + letter).
                let action = SHORTCUT_ACTIONS
                    .iter()
                    .find(|(id, _, default)| self.prefs.shortcuts.get(*id).map(String::as_str).unwrap_or(default) == c)
                    .map(|(id, _, _)| *id);
                match action {
                    Some("add") => self.update(Message::OpenAddDialog),
                    Some("batch") => self.update(Message::OpenBatchDialog),
                    Some("grabber") => self.update(Message::OpenLinkGrabber),
                    Some("find") => self.update(Message::FocusSearch),
                    Some("options") => self.update(Message::OpenOptions),
                    Some("pause") => self.update(Message::PauseSelected),
                    Some("resume") => self.update(Message::ResumeSelected),
                    Some("select_all") => self.update(Message::SelectAll),
                    _ => Task::none(),
                }
            }
            _ => Task::none(),
        }
    }

    /// Whole-window zoom (View › Zoom, Ctrl + = / - / 0).
    pub fn scale_factor(&self) -> f64 {
        self.prefs.ui_scale.clamp(0.75, 2.0) as f64
    }

    /// The space the layout has: the window's size with the zoom taken into account.
    pub(super) fn room(&self) -> iced::Size {
        self.window * (1.0 / self.scale_factor() as f32)
    }

    pub fn subscription(&self) -> Subscription<Message> {
        let sub = self.queue_manager.subscribe();
        Subscription::batch([
            iced::time::every(Duration::from_millis(crate::config::system::UI_TICK_INTERVAL_MS)).map(|_| Message::Tick),
            iced::time::every(Duration::from_secs(2)).map(|_| Message::LoadIcons),
            iced::time::every(Duration::from_secs(600)).map(|_| Message::UpdateTick),
            Subscription::run_with_id(
                "queue_events",
                futures::stream::unfold(sub, |mut sub| async move {
                    loop {
                        match sub.recv().await {
                            Ok(snap) => return Some((Message::SnapshotReceived(snap), sub)),
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                        }
                    }
                }),
            ),
            event::listen_with(on_event),
            window::close_requests().map(Message::WindowCloseRequested),
        ])
    }
}

fn on_event(event: Event, status: event::Status, _window: window::Id) -> Option<Message> {
    match event {
        Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::CursorMoved(position)),
        Event::Window(window::Event::Opened { size, .. }) => Some(Message::WindowOpened(size)),
        Event::Window(window::Event::Resized(size)) => Some(Message::WindowResized(size)),
        Event::Keyboard(keyboard::Event::ModifiersChanged(m)) => Some(Message::ModifiersChanged(m)),
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            let is_escape = matches!(key, Key::Named(Named::Escape));
            // Keys a text field consumed (typing, Delete inside an input) aren't shortcuts.
            if status == event::Status::Captured && !is_escape {
                None
            } else {
                Some(Message::KeyPressed(key, modifiers))
            }
        }
        _ => None,
    }
}

/// Hides the window (it stays in the tray) or brings it back to the front.
/// Copies the program and its DLLs / FFmpeg into `target` with a portable.txt marker, so
/// that copy keeps its settings and list in its own data folder.
fn create_portable(target: &std::path::Path) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let src = exe.parent().ok_or("no program folder")?;
    std::fs::create_dir_all(target.join("data")).map_err(|e| e.to_string())?;
    for e in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        let wanted = p == exe || name.ends_with(".dll") || name == "ffmpeg.exe" || name == "ffprobe.exe" || name == "yt-dlp.exe";
        if p.is_file() && wanted {
            std::fs::copy(&p, target.join(e.file_name())).map_err(|e| e.to_string())?;
        }
    }
    std::fs::write(target.join("portable.txt"), "Settings and the download list are kept in the data folder next to this file.\n").map_err(|e| e.to_string())?;
    // Start the copy with the current settings.
    let _ = std::fs::copy(crate::config::Config::app_data_dir().join("settings.json"), target.join("data").join("settings.json"));
    Ok(target.display().to_string())
}

fn set_window_hidden(hidden: bool) -> Task<Message> {
    iced::window::get_latest().and_then(move |id| {
        if hidden {
            window::change_mode(id, window::Mode::Hidden)
        } else {
            Task::batch([window::change_mode(id, window::Mode::Windowed), window::gain_focus(id)])
        }
    })
}

/// Makes the native title bar dark or light to match the app (Windows 10 1809+ / 11).
fn sync_title_bar(dark: bool) -> Task<Message> {
    iced::window::get_latest().and_then(move |id| {
        iced::window::run_with_handle(id, move |handle| set_title_bar_dark(handle, dark)).discard()
    })
}

#[cfg(windows)]
fn set_title_bar_dark(handle: iced::window::raw_window_handle::WindowHandle<'_>, dark: bool) {
    use iced::window::raw_window_handle::RawWindowHandle;
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: isize, attribute: u32, value: *const core::ffi::c_void, size: u32) -> i32;
    }
    const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    if let RawWindowHandle::Win32(w) = handle.as_raw() {
        let value: i32 = dark as i32;
        // SAFETY: hwnd comes from the live window and `value` outlives the call.
        unsafe {
            DwmSetWindowAttribute(
                w.hwnd.get(),
                DWMWA_USE_IMMERSIVE_DARK_MODE,
                &value as *const i32 as *const core::ffi::c_void,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(not(windows))]
fn set_title_bar_dark(_handle: iced::window::raw_window_handle::WindowHandle<'_>, _dark: bool) {}

/// Opens a file with its default app, or shows it in the file manager.
fn open_path(path: &str, reveal: bool) {
    PlatformServiceImpl.open_path(std::path::Path::new(path), reveal);
}

/// "1.2.3.4:6881" or "[2001:db8::1]:6881" -> (ip, port).
fn parse_peer(s: &str) -> Option<(String, u16)> {
    let s = s.trim();
    let (host, port) = if let Some(rest) = s.strip_prefix('[') {
        let (h, p) = rest.split_once("]:")?;
        (h.to_string(), p)
    } else {
        let (h, p) = s.rsplit_once(':')?;
        (h.to_string(), p)
    };
    let port: u16 = port.parse().ok().filter(|p| *p > 0)?;
    host.parse::<std::net::IpAddr>().ok()?;
    Some((host, port))
}

#[cfg(test)]
mod peer_tests {
    #[test]
    fn parses_peers() {
        assert_eq!(super::parse_peer("203.0.113.5:6881"), Some(("203.0.113.5".into(), 6881)));
        assert_eq!(super::parse_peer("[2001:db8::1]:51413"), Some(("2001:db8::1".into(), 51413)));
        assert_eq!(super::parse_peer("example.com:80"), None);
        assert_eq!(super::parse_peer("1.2.3.4"), None);
    }
}

/// One download in an exported list.
#[derive(serde::Serialize, serde::Deserialize)]
struct ExportedDownload {
    url: String,
    filename: String,
    destination: String,
    status: String,
    total_bytes: u64,
}

/// All settings in one file (passwords stay in the keychain).
#[derive(serde::Serialize, serde::Deserialize)]
struct SettingsBundle {
    settings: Settings,
    ui: crate::ui::prefs::UiPrefs,
    torrent: crate::config::TorrentSettings,
}
