use crate::constants::Browser;
use crate::services::BrowserExtensionServiceTrait;
use std::path::{Path, PathBuf};

pub struct BrowserExtensionServiceImpl;

macro_rules! extension_files {
    ($folder:literal) => {
        &[
            ("manifest.json", include_bytes!(concat!("../../../../browser/", $folder, "/manifest.json"))),
            ("background.js", include_bytes!(concat!("../../../../browser/", $folder, "/background.js"))),
            ("content.js", include_bytes!(concat!("../../../../browser/", $folder, "/content.js"))),
            ("options.html", include_bytes!(concat!("../../../../browser/", $folder, "/options.html"))),
            ("options.js", include_bytes!(concat!("../../../../browser/", $folder, "/options.js"))),
            ("popup.html", include_bytes!(concat!("../../../../browser/", $folder, "/popup.html"))),
            ("popup.css", include_bytes!(concat!("../../../../browser/", $folder, "/popup.css"))),
            ("popup.js", include_bytes!(concat!("../../../../browser/", $folder, "/popup.js"))),
            ("logo.svg", include_bytes!(concat!("../../../../browser/", $folder, "/logo.svg"))),
            ("icons/icon16.png", include_bytes!(concat!("../../../../browser/", $folder, "/icons/icon16.png"))),
            ("icons/icon48.png", include_bytes!(concat!("../../../../browser/", $folder, "/icons/icon48.png"))),
            ("icons/icon128.png", include_bytes!(concat!("../../../../browser/", $folder, "/icons/icon128.png"))),
        ]
    };
}

type Files = &'static [(&'static str, &'static [u8])];
/// Chrome, Edge, Brave and Opera use the same files.
const CHROMIUM: Files = extension_files!("chrome");
const FIREFOX: Files = extension_files!("firefox");

fn files(browser: Browser) -> Files {
    if browser == Browser::Firefox { FIREFOX } else { CHROMIUM }
}

/// Writes the files that are missing or differ.
fn write(folder: &Path, files: Files) -> std::io::Result<()> {
    std::fs::create_dir_all(folder.join("icons"))?;
    for (name, contents) in files {
        let path = folder.join(name);
        if std::fs::read(&path).ok().as_deref() != Some(*contents) {
            std::fs::write(path, contents)?;
        }
    }
    Ok(())
}

impl BrowserExtensionServiceTrait for BrowserExtensionServiceImpl {
    fn folder(&self, browser: Browser) -> PathBuf {
        let name = if browser == Browser::Firefox { "firefox" } else { "chrome" };
        crate::config::Config::app_data_dir().join("browser-extension").join(name)
    }

    fn save(&self, browser: Browser) -> Result<PathBuf, String> {
        let folder = self.folder(browser);
        write(&folder, files(browser)).map_err(|e| format!("{}: {}", folder.display(), e))?;
        Ok(folder)
    }

    fn refresh(&self) {
        for browser in [Browser::Chrome, Browser::Firefox] {
            if self.folder(browser).join("manifest.json").exists() {
                if let Err(e) = self.save(browser) {
                    tracing::warn!("Couldn't update the browser extension: {}", e);
                }
            }
        }
    }
}
