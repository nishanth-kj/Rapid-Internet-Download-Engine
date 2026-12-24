use crate::constants::Browser;
use std::path::{Path, PathBuf};

/// Operating-system integration: link handler, start at login, files, power, sound, theme.
pub trait PlatformServiceTrait: Send + Sync {
    /// True when `idr://` links open this executable.
    fn url_handler_registered(&self) -> bool;
    /// Makes `idr://` links (sent by the browser extension) open this executable.
    fn register_url_handler(&self) -> Result<(), String>;
    /// Registers the handler when it is missing or points at another copy.
    fn ensure_url_handler(&self);
    /// True when the app starts at login.
    fn autostart_enabled(&self) -> bool;
    /// Turns start-at-login on or off.
    fn set_autostart(&self, on: bool) -> Result<(), String>;
    /// Opens a file with its default app, or shows it in the file manager.
    fn open_path(&self, path: &Path, reveal: bool);
    /// The browser's program, when it is installed.
    fn browser_program(&self, browser: Browser) -> Option<PathBuf>;
    /// Opens a new window or tab of that browser.
    fn open_browser(&self, program: &Path);
    /// Free bytes on the drive that holds `path` (None if it can't be read).
    fn free_space(&self, path: &Path) -> Option<u64>;
    /// Battery level (0-100) and whether the computer runs on it; None without a battery.
    fn battery(&self) -> Option<(u8, bool)>;
    /// Proxy a PAC script (or WPAD with "auto") chooses for `url`: Some(Some("host:port")),
    /// Some(None) = go direct, None = couldn't tell (not supported here, or the script failed).
    fn pac_proxy(&self, pac_url: &str, url: &str) -> Option<Option<String>>;
    /// System fonts covering `script` (Devanagari, Arabic, CJK, etc.), loaded for translated UIs.
    fn script_fonts(&self, script: &str) -> Vec<std::path::PathBuf>;
    /// Preferred system font family name on this OS for `script`.
    fn script_font_family(&self, script: &str) -> &'static str;
    /// Moves a file to the Recycle Bin / Trash; false if that isn't possible (then it stays).
    fn to_trash(&self, path: &Path) -> bool;
    /// Desktop notification (Windows toast, macOS Notification Center, notify-send).
    fn notify(&self, title: &str, body: &str);
    /// Puts the computer to sleep (`shutdown` = false) or shuts it down.
    fn power_action(&self, shutdown: bool);
    /// Plays a sound file; an empty path plays the system default sound.
    fn play_sound(&self, file: &str);
    /// True when the OS is in dark mode.
    fn system_prefers_dark(&self) -> bool;
}
