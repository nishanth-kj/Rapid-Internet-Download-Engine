//! The browser extension that comes inside the app.
use crate::support::app_data;
use idm_lib::constants::Browser;
use idm_lib::services::{BrowserExtensionServiceImpl, BrowserExtensionServiceTrait};
use std::path::{Path, PathBuf};

/// Every file in a folder, relative to it.
fn listing(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![folder.to_path_buf()];
    while let Some(dir) = open.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            if e.path().is_dir() {
                open.push(e.path());
            } else {
                found.push(e.path().strip_prefix(folder).unwrap().to_path_buf());
            }
        }
    }
    found.sort();
    found
}

#[test]
fn saves_the_whole_extension_and_keeps_it_up_to_date() {
    app_data();
    let service = BrowserExtensionServiceImpl;
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../browser");

    // Nothing is written for people who never asked for it.
    service.refresh();
    assert!(Browser::ALL.iter().all(|b| !service.folder(*b).exists()));

    for browser in Browser::ALL {
        let folder = service.save(browser).unwrap();
        assert!(folder.starts_with(app_data()));
        let original = source.join(match browser {
            Browser::Chrome => "chrome",
            Browser::Edge => "edge",
            Browser::Brave => "brave",
            Browser::Opera => "opera",
            Browser::Firefox => "firefox",
        });
        // Fails when a file is added to the extension but not to the app.
        assert_eq!(listing(&folder), listing(&original), "{}", browser.name());
        for file in listing(&original) {
            assert!(std::fs::read(folder.join(&file)).unwrap() == std::fs::read(original.join(&file)).unwrap(), "{file:?}");
        }
        assert!(browser.extensions_page().contains(':'));
    }

    let script = service.folder(Browser::Chrome).join("popup.js");
    std::fs::write(&script, "an older version").unwrap();
    service.refresh();
    assert!(std::fs::read(&script).unwrap() == std::fs::read(source.join("chrome/popup.js")).unwrap());
}
