//! Window layout preferences (columns, sort, theme, panes), saved to
//! `%APPDATA%\RIDE\ui.json`. Engine settings stay in `settings.json`.

use crate::config::Config;
use crate::ui::theme::{Accent, ThemeMode};
use iced::Length;
use serde::{Deserialize, Serialize};

/// A column of the download list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Column {
    FileName,
    Type,
    Size,
    Downloaded,
    Progress,
    Status,
    TimeLeft,
    TransferRate,
    Connections,
    LastTry,
    Added,
    SavePath,
    Url,
    Priority,
}

impl Column {
    pub const ALL: [Column; 14] = [
        Column::FileName,
        Column::Type,
        Column::Size,
        Column::Downloaded,
        Column::Progress,
        Column::Status,
        Column::TimeLeft,
        Column::TransferRate,
        Column::Connections,
        Column::LastTry,
        Column::Added,
        Column::SavePath,
        Column::Url,
        Column::Priority,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Column::FileName => "File Name",
            Column::Type => "Type",
            Column::Size => "Size",
            Column::Downloaded => "Downloaded",
            Column::Progress => "Progress",
            Column::Status => "Status",
            Column::TimeLeft => "Time Left",
            Column::TransferRate => "Transfer Rate",
            Column::Connections => "Conn.",
            Column::LastTry => "Last Try",
            Column::Added => "Added",
            Column::SavePath => "Save To",
            Column::Url => "URL",
            Column::Priority => "Priority",
        }
    }

    pub fn width(self) -> Length {
        match self {
            Column::FileName => Length::FillPortion(5),
            Column::Type => Length::Fixed(92.0),
            Column::Size => Length::Fixed(76.0),
            Column::Downloaded => Length::Fixed(92.0),
            Column::Progress => Length::Fixed(110.0),
            Column::Status => Length::Fixed(88.0),
            Column::TimeLeft => Length::Fixed(80.0),
            Column::TransferRate => Length::Fixed(86.0),
            Column::Connections => Length::Fixed(52.0),
            Column::LastTry => Length::Fixed(110.0),
            Column::Added => Length::Fixed(118.0),
            Column::SavePath => Length::FillPortion(3),
            Column::Url => Length::FillPortion(4),
            Column::Priority => Length::Fixed(70.0),
        }
    }

    /// The least space the column needs; the list scrolls sideways below that.
    pub fn min_width(self) -> f32 {
        match self.width() {
            Length::Fixed(w) => w,
            Length::FillPortion(n) => 36.0 * n as f32,
            _ => 0.0,
        }
    }

    /// File name can't be hidden; everything else is optional.
    pub fn hideable(self) -> bool {
        self != Column::FileName
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiPrefs {
    pub theme: ThemeMode,
    pub accent: Accent,
    pub columns: Vec<Column>,
    pub sort: Column,
    pub sort_descending: bool,
    pub show_categories: bool,
    pub show_details: bool,
    /// Put new files in `<download folder>\<Category>` by default.
    pub category_subfolders: bool,
    /// Open the live download window when a new download starts.
    pub show_progress_on_start: bool,
    /// Show the file in Explorer when a download finishes.
    pub open_folder_when_done: bool,
    /// Ask before removing downloads from the list.
    pub confirm_remove: bool,
    /// Show the connections table in the download window.
    pub progress_details: bool,
    /// Show "Download complete" when a download finishes.
    pub show_complete_dialog: bool,
    /// Offer to download links copied to the clipboard.
    pub monitor_clipboard: bool,
    /// Closing the window hides it to the system tray; downloads keep running.
    pub close_to_tray: bool,
    /// Start with the window hidden in the tray.
    pub start_minimized: bool,
    /// Look for a newer version when the app starts.
    pub check_updates: bool,
    /// Download folders used lately (newest first).
    pub recent_folders: Vec<String>,
    /// Whole-window zoom (0.75 – 2.0).
    pub ui_scale: f32,
    /// Ctrl + letter per action (see ui::app::SHORTCUT_ACTIONS).
    pub shortcuts: std::collections::HashMap<String, String>,
    /// Menu items to hide (their labels).
    pub hidden_menu_items: Vec<String>,
    /// Language file code ("en" = English).
    pub language: String,
    /// Each site's own icon (favicon) in the file name column.
    pub show_site_icons: bool,
    /// List row height in pixels.
    pub row_height: u32,
    /// Hours between update checks while the app runs (0 = only at start).
    pub update_every_hours: u32,
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            accent: Accent::Green,
            columns: vec![
                Column::FileName,
                Column::Size,
                Column::Progress,
                Column::Status,
                Column::TimeLeft,
                Column::TransferRate,
                Column::Connections,
                Column::LastTry,
            ],
            sort: Column::Added,
            sort_descending: true,
            show_categories: true,
            show_details: true,
            category_subfolders: false,
            show_progress_on_start: true,
            open_folder_when_done: false,
            confirm_remove: true,
            progress_details: false,
            show_complete_dialog: true,
            monitor_clipboard: false,
            close_to_tray: true,
            start_minimized: false,
            recent_folders: Vec::new(),
            ui_scale: 1.0,
            shortcuts: std::collections::HashMap::new(),
            hidden_menu_items: Vec::new(),
            language: "en".into(),
            show_site_icons: true,
            row_height: 22,
            update_every_hours: 24,
            check_updates: true,
        }
    }
}

impl UiPrefs {
    fn path() -> std::path::PathBuf {
        Config::app_data_dir().join("ui.json")
    }

    pub fn load() -> Self {
        let mut prefs: UiPrefs = std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        prefs.sanitize();
        prefs
    }

    pub fn save(&self) {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match serde_json::to_string_pretty(self) {
            Ok(json) => {
                if let Err(e) = std::fs::write(&path, json) {
                    tracing::warn!("Could not save UI preferences to {}: {}", path.display(), e);
                }
            }
            Err(e) => tracing::warn!("Could not serialize UI preferences: {}", e),
        }
    }

    /// Keeps File Name first, drops duplicates, and keeps columns in canonical order.
    fn sanitize(&mut self) {
        let chosen = std::mem::take(&mut self.columns);
        self.columns = Column::ALL
            .iter()
            .copied()
            .filter(|c| *c == Column::FileName || chosen.contains(c))
            .collect();
    }

    pub fn toggle_column(&mut self, col: Column) {
        if !col.hideable() {
            return;
        }
        if self.columns.contains(&col) {
            self.columns.retain(|c| *c != col);
        } else {
            self.columns.push(col);
        }
        self.sanitize();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_columns_fit_the_default_window() {
        // 1000 wide, minus the categories pane: no sideways scrolling out of the box.
        let need: f32 = UiPrefs::default().columns.iter().map(|c| c.min_width()).sum();
        assert!(need <= 819.0, "{need}");
        assert!(Column::FileName.min_width() >= 150.0);
    }
}
