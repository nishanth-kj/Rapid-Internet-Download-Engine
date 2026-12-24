use crate::constants::Browser;
use std::path::PathBuf;

/// The browser extension that comes inside the app.
pub trait BrowserExtensionServiceTrait: Send + Sync {
    /// Where the extension for this browser is kept. The browser loads it from here, so the
    /// folder must stay in place.
    fn folder(&self, browser: Browser) -> PathBuf;
    /// Writes the extension's files to its folder and returns the folder.
    fn save(&self, browser: Browser) -> Result<PathBuf, String>;
    /// After an app update: brings folders that are already in use up to date.
    fn refresh(&self);
}
