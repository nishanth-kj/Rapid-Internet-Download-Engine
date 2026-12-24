//! Modal dialogs shown over the main window.

use crate::constants::{Browser, HelperTool};
use crate::ui::i18n::{self, tr};
use crate::config::system::{
    APP_VERSION, MAX_CONCURRENT_DOWNLOADS, MAX_RETRIES_LIMIT, MAX_SEGMENTS, MIN_CONCURRENT_DOWNLOADS, MIN_RETRIES,
    MIN_SEGMENTS,
};
use crate::model::DownloadStatus;
use crate::ui::app::{add_url_input_id, Dialog, IcedApp, Message, OptionsTab};
use crate::ui::format::{self, CategoryGlyph, FileCategory};
use crate::ui::theme::{Accent, ThemeMode};
use crate::services::{WebUiServiceImpl, WebUiServiceTrait};
use crate::ui::view::{flat_button, icon, input_style, panel, primary_button, secondary_button, status_label};
use iced::widget::text::Wrapping;
use iced::widget::{
    button, checkbox, column, container, horizontal_rule, horizontal_space, pick_list, row, scrollable, text,
    text_editor, text_input, vertical_rule,
};
use iced::{Alignment, Background, Border, Color, Element, Length};
#[allow(unused_imports)]
use iced::widget::Space;

/// Corner radius of every dialog (the title bar rounds its top to match).
const DIALOG_RADIUS: f32 = 8.0;
/// What a dialog's title, buttons and padding take, plus a small margin around it.
const DIALOG_EXTRA: f32 = 130.0;

/// Keeps a page's right side clear of the scrollbar.
pub(super) fn beside_scrollbar<'a>(page: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(page).padding(iced::Padding { right: 14.0, ..Default::default() })
}

impl IcedApp {
    pub(super) fn view_dialog<'a>(&'a self, dialog: &'a Dialog) -> Element<'a, Message> {
        match dialog {
            Dialog::AddUrl => self.dialog_add(),
            Dialog::Batch => self.dialog_batch(),
            Dialog::Options => self.dialog_options(),
            Dialog::ConfirmDelete(ids) => self.dialog_delete(ids),
            Dialog::Properties(id) => self.dialog_properties(*id),
            Dialog::Complete(id) => self.dialog_complete(*id),
            Dialog::TorrentDetails(id) => self.dialog_torrent_details(*id),
            Dialog::CreateTorrent => self.dialog_create_torrent(),
            Dialog::About => self.dialog_about(),
            Dialog::Statistics => self.dialog_statistics(),
            Dialog::EditTags(ids) => self.dialog_edit_tags(ids),
            Dialog::Grabber => self.dialog_grabber(),
            Dialog::AddSearchPlugin => self.dialog_add_search_plugin(),
            Dialog::SearchPlugins => self.dialog_search_plugins(),
            Dialog::BrowserExtension => self.dialog_browser_extension(),
            Dialog::Plugins => self.dialog_plugins(),
            Dialog::Category(ids) => self.dialog_category(ids),
            Dialog::Prompt(kind, _) => self.dialog_prompt(*kind),
            Dialog::ConfirmExit => self.dialog_confirm_exit(),
            Dialog::TextView(title, body) => self.dialog_text_view(title, body),
        }
    }

    /// `height`, or less when the window is too small for a dialog that tall.
    pub(super) fn fit(&self, height: f32) -> Length {
        Length::Fixed(height.min(self.room().height - DIALOG_EXTRA).max(80.0))
    }

    pub(super) fn dialog_frame<'a>(
        &self,
        title: String,
        width: f32,
        body: Element<'a, Message>,
        footer: Element<'a, Message>,
    ) -> Element<'a, Message> {
        self.dialog_frame_icon("", title, width, body, footer)
    }

    /// Dialog with an icon and title in the top-left corner and ✕ in the top-right.
    pub(super) fn dialog_frame_icon<'a>(
        &self,
        glyph: &'static str,
        title: String,
        width: f32,
        body: Element<'a, Message>,
        footer: Element<'a, Message>,
    ) -> Element<'a, Message> {
        let p = self.palette;
        let room = self.room();
        let title = tr(&title);
        let title_bar = container(
            i18n::row(vec![
                icon(glyph, 13.0, p.accent).into(),
                text(title).size(13).shaping(i18n::shaping()).align_x(i18n::align_x()).into(),
                horizontal_space().into(),
                button(icon("\u{E8BB}", 11.0, p.text)).padding([2, 8]).on_press(Message::CloseDialog).style(flat_button(p, false)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
        )
        .padding([6, 12])
        .style(move |_t| container::Style {
            background: Some(Background::Color(p.toolbar)),
            text_color: Some(p.text),
            // Round the top to match the dialog's corners; the bottom meets the body.
            // Same colour and width as the dialog's border, so the header's edge lines
            // up with it on every side, including the line under the title.
            border: Border {
                color: p.border,
                width: 1.0,
                radius: iced::border::Radius {
                    top_left: DIALOG_RADIUS,
                    top_right: DIALOG_RADIUS,
                    bottom_right: 0.0,
                    bottom_left: 0.0,
                },
            },
            ..Default::default()
        });

        container(
            column![
                title_bar,
                // The buttons always stay visible: what doesn't fit above them scrolls.
                container(scrollable(container(body).padding([14, 16]))).max_height((room.height - DIALOG_EXTRA + 28.0).max(80.0)),
                horizontal_rule(1),
                container(footer).padding([10, 16]),
            ]
            .width(Length::Fixed(width.min(room.width - 8.0))),
        )
        .style(move |_t| container::Style {
            background: Some(Background::Color(p.background)),
            text_color: Some(p.text),
            border: Border { color: p.border, width: 1.0, radius: DIALOG_RADIUS.into() },
            shadow: iced::Shadow {
                color: Color { a: 0.35, ..Color::BLACK },
                offset: iced::Vector::new(0.0, 6.0),
                blur_radius: 24.0,
            },
        })
        .into()
    }

    /// A dialog's buttons. In a window narrower than `needs` they wrap to more lines.
    fn button_row<'a>(&self, needs: f32, buttons: Vec<Element<'a, Message>>) -> Element<'a, Message> {
        let row = i18n::row(buttons).spacing(8);
        if self.room().width < needs { row.wrap().into() } else { row.into() }
    }

    fn label<'a>(&self, s: &'a str) -> Element<'a, Message> {
        text(tr(s)).size(11.5).color(self.palette.muted).width(Length::Fixed(120.0)).shaping(i18n::shaping()).align_x(i18n::align_x()).into()
    }

    fn footer<'a>(&self, primary: &'a str, msg: Option<Message>, danger: bool) -> Element<'a, Message> {
        let p = self.palette;
        let mut primary_btn = button(text(tr(primary)).shaping(i18n::shaping()).size(12)).padding([6, 18]).on_press_maybe(msg);
        primary_btn = if danger {
            primary_btn.style(move |_t, status| button::Style {
                background: Some(Background::Color(if status == button::Status::Hovered {
                    Color { a: 0.88, ..p.danger }
                } else {
                    p.danger
                })),
                text_color: Color::WHITE,
                border: iced::border::rounded(3),
                ..Default::default()
            })
        } else {
            primary_btn.style(primary_button(p))
        };
        i18n::row(vec![
            horizontal_space().into(),
            button(text(tr("Cancel")).shaping(i18n::shaping()).size(12)).padding([6, 16]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
            primary_btn.into(),
        ])
        .spacing(8)
        .into()
    }

    fn dialog_add(&self) -> Element<'_, Message> {
        let p = self.palette;
        let a = &self.add;
        let url_ok = format::is_supported_link(&a.url);
        let category = FileCategory::from_filename(&a.filename);
        let dupe = url_ok && self.downloads.iter().any(|d| d.url == a.url.trim());

        let hint: Element<'_, Message> = if a.url.trim().is_empty() {
            text(tr("Paste an http(s) address or a magnet link.")).shaping(crate::ui::i18n::shaping()).size(10.5).color(p.muted).into()
        } else if !url_ok {
            text(tr("That doesn't look like an http(s) or magnet link.")).shaping(crate::ui::i18n::shaping()).size(10.5).color(p.danger).into()
        } else if dupe {
            text(tr("This address is already in your list. Adding it again creates a second copy.")).shaping(crate::ui::i18n::shaping())
                .size(10.5)
                .color(p.warning)
                .into()
        } else {
            row![icon(category.glyph(), 11.0, p.muted), text(format!("Category: {}", category.label())).size(10.5).color(p.muted)]
                .spacing(6)
                .into()
        };

        let mut body = column![
            i18n::row(vec![
                self.label("Address"),
                text_input("https://example.com/file.zip", &a.url)
                    .id(add_url_input_id())
                    .on_input(Message::AddUrlChanged)
                    .on_submit(Message::SubmitAdd)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
                button(text(tr("Paste")).shaping(i18n::shaping()).size(11.5)).padding([6, 10]).on_press(Message::PasteIntoAdd).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![self.label(""), hint]),
            i18n::row(vec![
                self.label("Save as"),
                text_input("Name from the address or server", &a.filename)
                    .on_input(Message::AddFilenameChanged)
                    .on_submit(Message::SubmitAdd)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                self.label("Category"),
                pick_list(&FileCategory::ALL[..], Some(a.category.unwrap_or(category)), Message::AddCategoryPicked)
                    .text_size(11.5)
                    .padding([4, 8])
                    .into(),
                text(if a.category.is_some() { "chosen" } else { "detected from the name" }).size(10.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                self.label("Save to folder"),
                text_input("Folder", &a.folder)
                    .on_input(Message::AddFolderChanged)
                    .on_submit(Message::SubmitAdd)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
                pick_list(&self.prefs.recent_folders[..], None::<String>, Message::AddFolderChanged).placeholder("Recent").text_size(11.5).padding([4, 8]).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                self.label("Mirrors"),
                text_input("optional: other addresses of the same file, separated by spaces", &a.mirrors)
                    .on_input(Message::AddMirrors)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                self.label("From page"),
                text_input("optional: the web page the link came from (some sites need it)", &a.referer)
                    .on_input(Message::AddReferer)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                self.label("Checksum"),
                text_input("optional: MD5, SHA-1 or SHA-256 to verify the file", &a.checksum)
                    .on_input(Message::AddChecksum)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                self.label(""),
                column![
                    i18n::check(tr("Put it in a category subfolder (e.g. …\\Video)"), a.category_subfolder, Message::AddCategorySubfolder, 13.0, 11.5),
                ]
                .spacing(6)
                .into(),
            ]),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        if let Some(err) = &a.error {
            body = body.push(i18n::row(vec![self.label(""), text(err).size(11.5).color(p.danger).into()]));
        }

        let footer = i18n::row(vec![
            horizontal_space().into(),
            button(text(tr("Cancel")).shaping(i18n::shaping()).size(12)).padding([6, 16]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
            button(text(tr("Download Later")).shaping(i18n::shaping()).size(12))
                .padding([6, 16])
                .on_press_maybe(url_ok.then_some(Message::AddLater))
                .style(secondary_button(p))
                .into(),
            button(text(tr("Start Download")).shaping(i18n::shaping()).size(12))
                .padding([6, 18])
                .on_press_maybe(url_ok.then_some(Message::SubmitAdd))
                .style(primary_button(p))
                .into(),
        ])
        .spacing(8);
        self.dialog_frame("Add New Download".into(), 600.0, body.into(), footer.into())
    }

    fn dialog_batch(&self) -> Element<'_, Message> {
        let p = self.palette;
        let links = format::extract_links(&self.batch.text());
        let body = column![
            text(tr("Paste links, one per line. Anything that isn't an http(s) or magnet link is skipped, and duplicates are merged.")).shaping(i18n::shaping())
                .size(11.5)
                .color(p.muted)
                .align_x(i18n::align_x()),
            text_editor(&self.batch)
                .placeholder("https://example.com/part1.zip\nhttps://example.com/part2.zip")
                .on_action(Message::BatchAction)
                .height(Length::Fixed(220.0))
                .size(11.5),
            i18n::row(vec![
                text(format!("{} link(s) found", links.len())).size(11.5).color(if links.is_empty() { p.muted } else { p.text }).into(),
                horizontal_space().into(),
                i18n::check(tr("Start downloading now"), self.batch_start_now, Message::BatchStartNow, 13.0, 11.5),
            ])
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Name")).shaping(i18n::shaping()).size(11.5).width(Length::Fixed(48.0)).align_x(i18n::align_x()).into(),
                text_input("prefix", &self.batch_prefix).on_input(Message::BatchPrefix).padding([4, 8]).size(11.5).width(Length::Fixed(120.0)).style(input_style(p)).into(),
                text_input("suffix", &self.batch_suffix).on_input(Message::BatchSuffix).padding([4, 8]).size(11.5).width(Length::Fixed(120.0)).style(input_style(p)).into(),
                i18n::check(tr("Number 01, 02…"), self.batch_numbered, Message::BatchNumbered, 13.0, 11.5),
                i18n::check(tr("Keep the original name"), self.batch_keep_name, Message::BatchKeepName, 13.0, 11.5),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(match links.first().and_then(|l| format::batch_name(l, 1, links.len().to_string().len().max(2), &self.batch_prefix, &self.batch_suffix, self.batch_numbered, self.batch_keep_name)) {
                Some(n) => format!("First file: {}", n),
                None => "Names come from the addresses (or the server).".into(),
            })
            .size(10.5)
            .color(p.muted),
            text(format!("Files go to {}", self.settings.download_dir)).size(10.5).color(p.muted),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        let label: &'static str = if links.is_empty() { "Add Links" } else { "Add All" };
        self.dialog_frame(
            "Add Batch Download".into(),
            620.0,
            body.into(),
            self.footer(label, (!links.is_empty()).then_some(Message::SubmitBatch), false),
        )
    }

    fn dialog_options(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let tab = |label: &'static str, t: OptionsTab| {
            button(container(text(tr(label)).shaping(i18n::shaping()).size(12).align_x(i18n::align_x())).width(Length::Fill).align_x(i18n::align_x()))
                .width(Length::Fill)
                .padding([6, 12])
                .on_press(Message::SetOptionsTab(t))
                .style(flat_button(p, self.options_tab == t))
        };
        let field = |label: &'static str, value: &str, on: fn(String) -> Message, hint: String| {
            column![
                i18n::row(vec![
                    text(tr(label)).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(190.0)).align_x(i18n::align_x()).into(),
                    text_input("", value)
                        .on_input(on)
                        .on_submit(Message::SaveOptions)
                        .padding([5, 8])
                        .size(12)
                        .width(Length::Fixed(120.0))
                        .style(input_style(p))
                        .into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
                i18n::row(vec![text("").width(Length::Fixed(198.0)).into(), text(hint).size(10.5).color(p.muted).align_x(i18n::align_x()).into()]),
            ]
            .spacing(2)
            .align_x(i18n::align_x())
        };

        let page: Element<'_, Message> = match self.options_tab {
            OptionsTab::General => column![
                text(tr("Default download folder")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
                text_input("C:\\Users\\you\\Downloads", &o.download_dir)
                    .on_input(Message::OptDownloadDir)
                    .on_submit(Message::SaveOptions)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p)),
                i18n::row(vec![
                    text(tr("If the file name exists")).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(150.0)).align_x(i18n::align_x()).into(),
                    pick_list(&crate::constants::FileExistsAction::ALL[..], Some(o.if_file_exists), Message::OptFileExists).text_size(12).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
                i18n::check(tr("Add the date to new file names"), o.add_date_to_names, Message::OptAddDate, 14.0, 12.0),
                i18n::check(tr("Sort new downloads into category subfolders by default"), o.category_subfolders, Message::OptCategorySubfolders, 13.0, 11.5),
                text(tr("Browser links (idr://) and batch downloads always use the default folder.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
                horizontal_rule(1),
                i18n::check(tr("Open the download window when a download starts"), o.show_progress_on_start, Message::OptShowProgress, 13.0, 11.5),
                i18n::check(tr("Show the file in Explorer when a download finishes"), o.open_folder_when_done, Message::OptOpenFolderDone, 13.0, 11.5),
                i18n::check(tr("Show the \"Download complete\" dialog"), o.show_complete_dialog, Message::OptShowComplete, 13.0, 11.5),
                i18n::check(tr("Watch the clipboard and offer to download copied links"), o.monitor_clipboard, Message::OptMonitorClipboard, 13.0, 11.5),
                i18n::check(tr("Ask before removing downloads"), o.confirm_remove, Message::OptConfirmRemove, 13.0, 11.5),
                i18n::check(tr("Keep running in the system tray when the window is closed"), o.close_to_tray, Message::OptCloseToTray, 14.0, 12.0),
                i18n::check(tr("Start minimized to the tray"), o.start_minimized, Message::OptStartMinimized, 14.0, 12.0),
                i18n::check(tr("Check for a newer version when the app starts"), o.check_updates, Message::OptCheckUpdates, 14.0, 12.0),
                i18n::check(tr("Start RIDE when I sign in"), o.start_with_windows, Message::OptStartWithWindows, 13.0, 11.5),
            ]
            .spacing(8)
            .align_x(i18n::align_x())
            .into(),
            OptionsTab::Connection => column![
                field(
                    "Simultaneous downloads",
                    &o.max_concurrent,
                    Message::OptConcurrent,
                    format!("{}–{}", MIN_CONCURRENT_DOWNLOADS, MAX_CONCURRENT_DOWNLOADS)
                ),
                field(
                    "Connections per download",
                    &o.max_segments,
                    Message::OptSegments,
                    format!("{}–{}. Used only when the server accepts byte ranges.", MIN_SEGMENTS, MAX_SEGMENTS)
                ),
                field(
                    "Retries after an error",
                    &o.max_retries,
                    Message::OptRetries,
                    format!("{}–{}", MIN_RETRIES, MAX_RETRIES_LIMIT)
                ),
                i18n::row(vec![
                    text(tr("Speed mode")).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(190.0)).align_x(i18n::align_x()).into(),
                    pick_list(&crate::constants::SpeedMode::ALL[..], Some(o.speed_mode), Message::OptSpeedMode).text_size(12).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
                i18n::row(vec![
                    text(tr("User agent")).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(190.0)).align_x(i18n::align_x()).into(),
                    text_input("Built-in (browser-like)", &o.user_agent)
                        .on_input(Message::OptUserAgent)
                        .padding([4, 8])
                        .size(12)
                        .style(input_style(p))
                        .into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
                field(
                    "Custom limit (KB/s)",
                    &o.speed_limit,
                    Message::OptSpeedLimit,
                    "Used when the speed mode is Custom. Applies to all downloads at once.".into()
                ),
                horizontal_rule(1),
                i18n::row(vec![
                    i18n::check(tr("Download quota: stop starting downloads after"), o.quota_enabled, Message::OptQuotaEnabled, 14.0, 12.0),
                    text_input("2048", &o.quota_mb).on_input(Message::OptQuotaMb).padding([3, 6]).size(12).width(Length::Fixed(70.0)).style(input_style(p)).into(),
                    text(tr("MB in")).shaping(i18n::shaping()).size(12).into(),
                    text_input("24", &o.quota_hours).on_input(Message::OptQuotaHours).padding([3, 6]).size(12).width(Length::Fixed(50.0)).style(input_style(p)).into(),
                    text(tr("hours")).shaping(i18n::shaping()).size(12).into(),
                ])
                .spacing(6)
                .align_y(Alignment::Center),
                horizontal_rule(1),
                text(tr("Connections per server (overrides the number above; * matches anything, e.g. *.example.com)")).shaping(i18n::shaping()).size(11).color(p.muted).align_x(i18n::align_x()),
                self.server_limits_list(),
                text(tr("Changes apply to downloads you add or restart from now on.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
            ]
            .spacing(8)
            .align_x(i18n::align_x())
            .into(),
            OptionsTab::Proxy => self.options_proxy_page(),
            OptionsTab::Logins => self.options_logins_page(),
            OptionsTab::Scheduler => self.options_scheduler_page(),
            OptionsTab::Rss => self.options_rss_page(),
            OptionsTab::WebUi => self.options_web_page(),
            OptionsTab::LinkRules => self.options_link_rules_page(),
            OptionsTab::Advanced => self.options_advanced_page(),
            OptionsTab::Files => self.options_files_page(),
            OptionsTab::Notifications => self.options_notifications_page(),
            OptionsTab::Torrent => self.options_torrent_page(),
            OptionsTab::Appearance => column![
                i18n::row(vec![
                    text(tr("Theme")).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(190.0)).align_x(i18n::align_x()).into(),
                    pick_list(&ThemeMode::ALL[..], Some(o.theme), Message::OptTheme).text_size(12).into(),
                ])
                .align_y(Alignment::Center),
                i18n::row(vec![
                    text(tr("Download progress colour")).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(190.0)).align_x(i18n::align_x()).into(),
                    pick_list(&Accent::ALL[..], Some(o.accent), Message::OptAccent).text_size(12).into(),
                ])
                .align_y(Alignment::Center),
                self.accent_swatches(o.accent, o.theme),
                text(tr("Column choice, sort order and pane visibility are under the View menu and are remembered automatically.")).shaping(i18n::shaping())
                    .size(10.5)
                    .color(p.muted)
                    .align_x(i18n::align_x()),
            ]
            .spacing(10)
            .align_x(i18n::align_x())
            .into(),
        };

        // The pages need this much width; in a smaller (or zoomed) window they scroll sideways.
        let room = self.room();
        let page: Element<'_, Message> = if room.width < 720.0 {
            use iced::widget::scrollable::{Direction, Scrollbar};
            let page = container(page).width(Length::Fixed(560.0)).padding(iced::Padding { right: 14.0, bottom: 14.0, ..Default::default() });
            scrollable(page).direction(Direction::Both { vertical: Scrollbar::new(), horizontal: Scrollbar::new() }).width(Length::Fill).into()
        } else {
            scrollable(beside_scrollbar(page)).into()
        };

        // Tabs rail on the start side (left in LTR, right in RTL).
        let tabs_col: Element<'_, Message> = column![
            tab("General", OptionsTab::General),
            tab("Connection", OptionsTab::Connection),
            tab("Proxy", OptionsTab::Proxy),
            tab("Site logins", OptionsTab::Logins),
            tab("Scheduler", OptionsTab::Scheduler),
            tab("RSS", OptionsTab::Rss),
            tab("Web interface", OptionsTab::WebUi),
            tab("Link grabber", OptionsTab::LinkRules),
            tab("Advanced", OptionsTab::Advanced),
            tab("Files", OptionsTab::Files),
            tab("Notifications", OptionsTab::Notifications),
            tab("Torrent", OptionsTab::Torrent),
            tab("Appearance", OptionsTab::Appearance),
        ]
        .spacing(2)
        .width(Length::Fixed(150.0))
        .into();
        let mut body = column![
            i18n::row(vec![
                if room.height < 540.0 { scrollable(beside_scrollbar(tabs_col)).into() } else { tabs_col },
                vertical_rule(1).into(),
                container(page).height(Length::Fill).width(Length::Fill).padding([6, 4]).into(),
            ])
            .height(self.fit(440.0))
            .spacing(10),
        ]
        .spacing(6);
        if let Some(err) = &o.error {
            body = body.push(text(err).size(11.5).color(p.danger));
        }
        self.dialog_frame("Options".into(), 820.0, body.into(), self.footer("Save", Some(Message::SaveOptions), false))
    }

    fn options_proxy_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let manual = matches!(o.proxy_mode, crate::constants::ProxyMode::Http | crate::constants::ProxyMode::Socks5);
        let lbl = |s: &'static str| text(tr(s)).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(120.0)).align_x(i18n::align_x());
        let input = |ph: &'static str, v: &str, f: fn(String) -> Message, w: f32| {
            text_input(ph, v)
                .on_input_maybe(manual.then_some(f))
                .padding([4, 8])
                .size(12)
                .width(Length::Fixed(w))
                .style(input_style(p))
        };
        column![
            i18n::row(vec![
                lbl("Proxy").into(),
                pick_list(&crate::constants::ProxyMode::ALL[..], Some(o.proxy_mode), Message::OptProxyMode).text_size(12).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![lbl("Address").into(), input("proxy.example.com", &o.proxy_host, Message::OptProxyHost, 260.0).into(), text(tr("Port")).shaping(i18n::shaping()).size(11.5).color(p.muted).into(), input("8080", &o.proxy_port, Message::OptProxyPort, 80.0).into()])
                .spacing(8)
                .align_y(Alignment::Center),
            i18n::row(vec![lbl("User name").into(), input("optional", &o.proxy_user, Message::OptProxyUser, 200.0).into()])
                .spacing(8)
                .align_y(Alignment::Center),
            i18n::row(vec![
                lbl("Password").into(),
                text_input("unchanged", &o.proxy_password)
                    .secure(true)
                    .on_input_maybe(manual.then_some(Message::OptProxyPassword))
                    .padding([4, 8])
                    .size(12)
                    .width(Length::Fixed(200.0))
                    .style(input_style(p))
                    .into(),
                text(tr("stored in the system keychain")).shaping(i18n::shaping()).size(10.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![lbl("Don't use it for").into(), input("localhost .lan 192.168.1.10", &o.proxy_bypass, Message::OptProxyBypass, 320.0).into()])
                .spacing(8)
                .align_y(Alignment::Center),
            text(tr("SOCKS5 also sends name lookups through the proxy. \"System settings\" uses the HTTP_PROXY, HTTPS_PROXY and NO_PROXY environment variables.")).shaping(i18n::shaping())
                .size(10.5)
                .color(p.muted)
                .align_x(i18n::align_x()),
            text(tr("Applies to downloads started after saving.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(8)
        .align_x(i18n::align_x())
        .into()
    }

    fn server_limits_list(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let mut col = column![].spacing(4);
        for (i, (pat, max)) in o.server_limits.iter().enumerate() {
            col = col.push(
                i18n::row(vec![
                    text(pat.clone()).size(12).width(Length::Fill).align_x(i18n::align_x()).into(),
                    text(format!("{} connection(s)", max)).size(12).color(p.muted).into(),
                    button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::LimitRemove(i)).style(secondary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        col.push(
            i18n::row(vec![
                text_input("*.example.com", &o.limit_pattern).on_input(Message::LimitPattern).on_submit(Message::LimitAdd).padding([4, 8]).size(12).style(input_style(p)).into(),
                text_input("2", &o.limit_max).on_input(Message::LimitMax).padding([4, 8]).size(12).width(Length::Fixed(50.0)).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::LimitAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .into()
    }

    fn options_files_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let mut folders = column![text(tr("Save each category to its own folder (empty = the default folder)")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x())].spacing(5).align_x(i18n::align_x());
        for (i, (cat, folder)) in o.category_folders.iter().enumerate() {
            folders = folders.push(
                i18n::row(vec![
                    text(tr(*cat)).shaping(i18n::shaping()).size(12).width(Length::Fixed(110.0)).align_x(i18n::align_x()).into(),
                    text_input(&o.download_dir, folder)
                        .on_input(move |v| Message::OptCategoryFolder(i, v))
                        .padding([4, 8])
                        .size(12)
                        .style(input_style(p))
                        .into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        column![
            folders,
            horizontal_rule(1),
            text(tr("When a download finishes")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            i18n::check(tr("Convert video streams (.m3u8) to .mp4 with FFmpeg when it's installed"), !o.keep_streams_as_ts, |b| Message::OptKeepTs(!b), 14.0, 12.0),
            i18n::row(vec![
                text(tr("Move the file to")).shaping(i18n::shaping()).size(12).width(Length::Fixed(110.0)).align_x(i18n::align_x()).into(),
                text_input("leave it where it was saved", &o.move_finished_to)
                    .on_input(Message::OptMoveFinishedTo)
                    .padding([4, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Remove it from the list after")).shaping(i18n::shaping()).size(12).into(),
                text_input("0", &o.remove_after_days)
                    .on_input(Message::OptRemoveAfterDays)
                    .padding([4, 8])
                    .size(12)
                    .width(Length::Fixed(60.0))
                    .style(input_style(p))
                    .into(),
                text(tr("days (0 = never; the file is kept)")).shaping(i18n::shaping()).size(12).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .align_x(i18n::align_x())
        .into()
    }

    fn options_notifications_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let snd = &o.sounds;
        let sound_row = |label: &'static str, k: u8, v: &str| {
            i18n::row(vec![
                text(tr(label)).shaping(i18n::shaping()).size(12).width(Length::Fixed(120.0)).align_x(i18n::align_x()).into(),
                text_input("system sound", v)
                    .on_input_maybe(snd.enabled.then_some(move |x| Message::OptSoundFile(k, x)))
                    .padding([4, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
                button(text(tr("Play")).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::TestSound(k)).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center)
        };
        let av = &o.antivirus;
        column![
            i18n::check(tr("Play sounds"), snd.enabled, Message::OptSoundsEnabled, 14.0, 12.0),
            sound_row("Download finished", 0, &snd.on_complete),
            sound_row("Download failed", 1, &snd.on_error),
            sound_row("All downloads done", 2, &snd.on_all_done),
            text(tr("Leave a box empty for the system's default sound; or type the path to a .wav file.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
            horizontal_rule(1),
            i18n::check(tr("Scan each finished file for viruses"), av.enabled, Message::OptAvEnabled, 14.0, 12.0),
            i18n::row(vec![
                text(tr("Scanner")).shaping(i18n::shaping()).size(12).width(Length::Fixed(120.0)).align_x(i18n::align_x()).into(),
                text_input("path to the scanner program", &av.program)
                    .on_input_maybe(av.enabled.then_some(Message::OptAvProgram))
                    .padding([4, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Arguments")).shaping(i18n::shaping()).size(12).width(Length::Fixed(120.0)).align_x(i18n::align_x()).into(),
                text_input("\"%f\"", &av.arguments)
                    .on_input_maybe(av.enabled.then_some(Message::OptAvArgs))
                    .padding([4, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(tr("%f is replaced with the file's path. The default is Microsoft Defender on Windows.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
            horizontal_rule(1),
            text(tr("Run a program when a download finishes")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            i18n::row(vec![
                text(tr("Program")).shaping(i18n::shaping()).size(12).width(Length::Fixed(120.0)).align_x(i18n::align_x()).into(),
                text_input("none", &o.run_on_finish).on_input(Message::OptRunOnFinish).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Arguments")).shaping(i18n::shaping()).size(12).width(Length::Fixed(120.0)).align_x(i18n::align_x()).into(),
                text_input("\"%f\"", &o.run_on_finish_args).on_input(Message::OptRunOnFinishArgs).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(tr("%f = file path, %n = file name, %u = address. Also runs for finished torrents.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(10)
        .align_x(i18n::align_x())
        .into()
    }

    fn speed_window_section(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = &self.options.scheduler;
        let on = s.speed_enabled;
        let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let mut day_items: Vec<Element<'_, Message>> = Vec::with_capacity(7);
        for (i, n) in names.iter().enumerate() {
            let cb = checkbox(*n, s.speed_days[i]).size(14).text_size(12);
            day_items.push(if on { cb.on_toggle(move |b| Message::SchedSpeedDay(i, b)).into() } else { cb.into() });
        }
        let days = i18n::row(day_items).spacing(10);
        let time = |v: &str, f: fn(String) -> Message| {
            text_input("HH:MM", v).on_input_maybe(on.then_some(f)).padding([4, 8]).size(12).width(Length::Fixed(80.0)).style(input_style(p))
        };
        column![
            i18n::check(tr("Use a different speed at set times"), on, Message::SchedSpeedEnabled, 14.0, 12.0),
            i18n::row(vec![
                text(tr("From")).shaping(i18n::shaping()).size(12).into(),
                time(&s.speed_from, Message::SchedSpeedFrom).into(),
                text(tr("to")).shaping(i18n::shaping()).size(12).into(),
                time(&s.speed_to, Message::SchedSpeedTo).into(),
                pick_list(&crate::constants::SpeedMode::ALL[..], Some(s.speed_mode), Message::SchedSpeedMode).text_size(12).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            days,
            text(tr("Outside these hours the normal speed mode applies. A window like 22:00–06:00 runs overnight.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(8)
        .align_x(i18n::align_x())
        .into()
    }

    fn options_web_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let lbl = |t: &'static str| text(tr(t)).shaping(i18n::shaping()).size(12).width(Length::Fixed(130.0)).align_x(i18n::align_x());
        let running = WebUiServiceImpl::global().address();
        column![
            i18n::check(tr("Control downloads from a web browser"), o.web_ui.enabled, Message::WebEnabled, 14.0, 12.0),
            i18n::row(vec![
                lbl("Port").into(),
                text_input("8780", &o.web_port).on_input(Message::WebPort).padding([4, 8]).size(12).width(Length::Fixed(90.0)).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                lbl("User name").into(),
                text_input("admin", &o.web_ui.username).on_input(Message::WebUser).padding([4, 8]).size(12).width(Length::Fixed(200.0)).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                lbl("Password").into(),
                text_input("leave empty to keep the saved one", &o.web_password)
                    .on_input(Message::WebPassword)
                    .secure(true)
                    .padding([4, 8])
                    .size(12)
                    .width(Length::Fixed(260.0))
                    .style(input_style(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::check(tr("Allow other devices on my network (phone, other computers)"), o.web_ui.allow_lan, Message::WebAllowLan, 14.0, 12.0),
            text(tr("Off: only this computer can open it. On: anyone on your network who has the password can. Open it by IP address (for example http://192.168.1.20:8780). There is no HTTPS, so use it only on networks you trust.")).shaping(i18n::shaping())
                .size(10.5)
                .color(p.muted)
                .align_x(i18n::align_x()),
            i18n::row(vec![
                text(match &running {
                    Some(a) => format!("Running at {}", a),
                    None => "Not running".to_string(),
                })
                .size(12)
                .into(),
                horizontal_space().into(),
                button(text(tr("Open in browser")).shaping(i18n::shaping()).size(11))
                    .padding([3, 10])
                    .on_press_maybe(running.is_some().then_some(Message::OpenWebUi))
                    .style(secondary_button(p))
                    .into(),
            ])
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .align_x(i18n::align_x())
        .into()
    }

    fn options_rss_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let mut feeds = column![].spacing(4).align_x(i18n::align_x());
        if o.rss.feeds.is_empty() {
            feeds = feeds.push(text(tr("No feeds yet.")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()));
        }
        for (i, f) in o.rss.feeds.iter().enumerate() {
            let rule = match (f.must_contain.is_empty(), f.must_not_contain.is_empty()) {
                (true, true) => "every new item".to_string(),
                (false, true) => format!("titles with: {}", f.must_contain),
                (true, false) => format!("titles without: {}", f.must_not_contain),
                (false, false) => format!("with: {} · without: {}", f.must_contain, f.must_not_contain),
            };
            feeds = feeds.push(
                i18n::row(vec![
                    column![text(f.url.clone()).size(12).wrapping(Wrapping::Glyph), text(rule).size(10.5).color(p.muted)].width(Length::Fill).into(),
                    button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::RssRemove(i)).style(secondary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let inp = |ph: &'static str, v: &str, f: fn(String) -> Message| {
            text_input(ph, v).on_input(f).padding([4, 8]).size(12).style(input_style(p))
        };
        column![
            i18n::row(vec![
                i18n::check(tr("Check feeds every"), o.rss.enabled, Message::RssEnabled, 14.0, 12.0),
                text_input("30", &o.rss_refresh).on_input(Message::RssRefresh).padding([3, 6]).size(12).width(Length::Fixed(60.0)).style(input_style(p)).into(),
                text(tr("minutes")).shaping(i18n::shaping()).size(12).into(),
                horizontal_space().into(),
                button(text(tr("Check now")).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::RssCheckNow).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            feeds,
            horizontal_rule(1),
            text(tr("Add a feed")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            inp("https://example.com/feed.xml", &o.rss_new_url, Message::RssNewUrl),
            i18n::row(vec![
                inp("title must contain (words)", &o.rss_new_contains, Message::RssNewContains).into(),
                inp("…and not contain", &o.rss_new_not, Message::RssNewNot).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::RssAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
            text(tr("Matching items (magnet, .torrent or file links) are added automatically. A feed without words only downloads items that appear after it was added. \"Check now\" uses the saved settings.")).shaping(i18n::shaping())
                .size(10.5)
                .color(p.muted)
                .align_x(i18n::align_x()),
        ]
        .spacing(8)
        .align_x(i18n::align_x())
        .into()
    }

    fn options_scheduler_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = &self.options.scheduler;
        let on = s.enabled;
        let lbl = |t: &'static str| text(tr(t)).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(150.0)).align_x(i18n::align_x());
        let time = |ph: &'static str, v: &str, f: fn(String) -> Message| {
            text_input(ph, v).on_input_maybe(on.then_some(f)).padding([4, 8]).size(12).width(Length::Fixed(90.0)).style(input_style(p))
        };
        let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let mut day_items: Vec<Element<'_, Message>> = Vec::with_capacity(7);
        for (i, n) in names.iter().enumerate() {
            let cb = checkbox(*n, s.days[i]).size(14).text_size(12);
            day_items.push(if on { cb.on_toggle(move |b| Message::SchedDay(i, b)).into() } else { cb.into() });
        }
        let days = i18n::row(day_items).spacing(10);
        column![
            i18n::check(tr("Start and stop downloads on a schedule"), on, Message::SchedEnabled, 14.0, 12.0),
            i18n::row(vec![lbl("Start downloads at").into(), time("02:00", &s.start_at, Message::SchedStart).into(), text(tr("24-hour, empty = don't start")).shaping(i18n::shaping()).size(10.5).color(p.muted).into()])
                .spacing(8)
                .align_y(Alignment::Center),
            i18n::row(vec![lbl("Stop downloads at").into(), time("07:00", &s.stop_at, Message::SchedStop).into(), text(tr("empty = don't stop")).shaping(i18n::shaping()).size(10.5).color(p.muted).into()])
                .spacing(8)
                .align_y(Alignment::Center),
            i18n::row(vec![lbl("On these days").into(), days.into()]).spacing(8).align_y(Alignment::Center),
            i18n::row(vec![
                lbl("When all are finished").into(),
                pick_list(&crate::constants::WhenDone::ALL[..], Some(s.when_done), Message::SchedWhenDone).text_size(12).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            self.speed_window_section(),
            text(tr("The start time resumes every paused or queued download. The finished action runs once, after a scheduled start, when nothing is downloading or waiting. Shut down waits 60 seconds (run \"shutdown /a\" to cancel on Windows).")).shaping(i18n::shaping())
                .size(10.5)
                .color(p.muted)
                .align_x(i18n::align_x()),
        ]
        .spacing(10)
        .align_x(i18n::align_x())
        .into()
    }

    fn options_logins_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let o = &self.options;
        let mut list = column![i18n::row(vec![
            text(tr("Site")).shaping(i18n::shaping()).size(11).color(p.muted).width(Length::FillPortion(3)).align_x(i18n::align_x()).into(),
            text(tr("User")).shaping(i18n::shaping()).size(11).color(p.muted).width(Length::FillPortion(2)).align_x(i18n::align_x()).into(),
            text("").width(Length::Fixed(70.0)).into(),
        ])]
        .spacing(4)
        .align_x(i18n::align_x());
        if o.logins.is_empty() {
            list = list.push(text(tr("No saved logins.")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()));
        }
        for (i, (site, user, pw)) in o.logins.iter().enumerate() {
            list = list.push(
                i18n::row(vec![
                    text(site.clone()).size(12).width(Length::FillPortion(3)).align_x(i18n::align_x()).into(),
                    text(if pw.is_empty() { user.clone() } else { format!("{}  (new password)", user) })
                        .size(12)
                        .width(Length::FillPortion(2))
                        .align_x(i18n::align_x())
                        .into(),
                    button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::LoginRemove(i)).style(secondary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        column![
            text(tr("User names and passwords for sites that ask you to sign in. The site also covers its subdomains.")).shaping(i18n::shaping())
                .size(11.5)
                .color(p.muted)
                .align_x(i18n::align_x()),
            list,
            horizontal_rule(1),
            i18n::row(vec![
                text_input("files.example.com", &o.login_site).on_input(Message::LoginSite).padding([4, 8]).size(12).style(input_style(p)).into(),
                text_input("user", &o.login_user).on_input(Message::LoginUser).padding([4, 8]).size(12).width(Length::Fixed(130.0)).style(input_style(p)).into(),
                text_input("password", &o.login_pass)
                    .secure(true)
                    .on_input(Message::LoginPass)
                    .on_submit(Message::LoginAdd)
                    .padding([4, 8])
                    .size(12)
                    .width(Length::Fixed(130.0))
                    .style(input_style(p))
                    .into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::LoginAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
            text(tr("Passwords are stored in the system keychain, never in settings files.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(8)
        .align_x(i18n::align_x())
        .into()
    }

    /// Clickable colour chips; the chosen one is outlined.
    fn accent_swatches(&self, chosen: Accent, mode: ThemeMode) -> Element<'_, Message> {
        let p = self.palette;
        let dark = mode.resolve() == ThemeMode::Dark;
        let mut chips: Vec<Element<'_, Message>> = vec![text("").width(Length::Fixed(190.0)).into()];
        for c in Accent::ALL {
            let color = c.color(dark);
            let on = c == chosen;
            chips.push(
                button(Space::new(Length::Fixed(22.0), Length::Fixed(22.0)))
                    .padding(0)
                    .on_press(Message::OptAccent(c))
                    .style(move |_t, _s| button::Style {
                        background: Some(Background::Color(color)),
                        border: Border { color: if on { p.text } else { p.border }, width: if on { 2.5 } else { 1.0 }, radius: 11.0.into() },
                        ..Default::default()
                    })
                    .into(),
            );
        }
        i18n::row(chips).spacing(6).into()
    }

    fn dialog_delete<'a>(&'a self, ids: &'a [i64]) -> Element<'a, Message> {
        let p = self.palette;
        let names: Vec<&str> = ids.iter().filter_map(|id| self.find(*id)).map(|d| d.filename.as_str()).collect();
        let running = ids
            .iter()
            .filter_map(|id| self.find(*id))
            .filter(|d| d.status == DownloadStatus::Downloading)
            .count();
        let mut list = column![].spacing(2).align_x(i18n::align_x());
        for n in names.iter().take(6) {
            list = list.push(text(format!("•  {}", n)).size(11.5).wrapping(Wrapping::None));
        }
        if names.len() > 6 {
            list = list.push(text(format!("…and {} more", names.len() - 6)).size(11.5).color(p.muted));
        }
        let mut body = column![
            text(format!("Remove {} download(s) from the list?", ids.len())).size(13).align_x(i18n::align_x()),
            list,
            i18n::check(tr("Also delete the downloaded files from disk"), self.delete_with_file, Message::DeleteWithFile, 13.0, 11.5),
            i18n::check(tr("Don't ask me again (change it in Options)"), self.delete_dont_ask, Message::DeleteDontAsk, 13.0, 11.5),
        ]
        .spacing(10)
        .align_x(i18n::align_x());
        if running > 0 {
            body = body.push(text(format!("{} of them are still downloading and will be stopped.", running)).size(11.5).color(p.warning));
        }
        self.dialog_frame("Remove Downloads".into(), 480.0, body.into(), self.footer("Remove", Some(Message::ConfirmDelete), true))
    }

    fn dialog_properties(&self, id: i64) -> Element<'_, Message> {
        let p = self.palette;
        let Some(d) = self.find(id) else {
            return self.dialog_frame(
                "Download".into(),
                420.0,
                text(tr("This download is no longer in the list.")).shaping(i18n::shaping()).size(12).align_x(i18n::align_x()).into(),
                i18n::row(vec![horizontal_space().into(), button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 16]).on_press(Message::CloseDialog).style(secondary_button(p)).into()]).into(),
            );
        };
        let meta = self.meta.get(&d.id);
        let category = FileCategory::from_filename(&d.filename);
        let dash = |v: String| if v.trim().is_empty() { "–".to_string() } else { v };
        // One label/value pair; labels share a fixed width so values line up.
        let kv = |k: &'static str, v: String| -> Element<'_, Message> {
            i18n::row(vec![
                text(tr(k)).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fixed(120.0)).align_x(i18n::align_x()).into(),
                text(dash(v)).size(12).wrapping(Wrapping::WordOrGlyph).shaping(i18n::shaping()).align_x(i18n::align_x()).into(),
            ])
            .spacing(8)
            .into()
        };

        // Header: file-type icon, name, address.
        let header = i18n::row(vec![
            icon(category.glyph(), 26.0, p.accent).into(),
            column![
                text(d.filename.clone()).size(14).wrapping(Wrapping::WordOrGlyph).align_x(i18n::align_x()),
                text(d.url.clone()).size(11).color(p.muted).wrapping(Wrapping::Glyph).align_x(i18n::align_x()),
            ]
            .spacing(2)
            .width(Length::Fill)
            .align_x(i18n::align_x())
            .into(),
        ])
        .spacing(12)
        .align_y(Alignment::Center);

        let resume = if d.segments.len() > 1 {
            "Yes".to_string()
        } else if d.total_bytes == 0 {
            "Unknown".to_string()
        } else {
            "Single connection".to_string()
        };
        let downloading = d.status == DownloadStatus::Downloading;
        let connections = d.segments.iter().filter(|s| s.is_active).count();

        // Status grid in two columns, like the classic progress window.
        let grid = i18n::row(vec![
            column![
                kv("Status", status_label(d)),
                kv("Downloaded", format!("{} ({:.1}%)", format::bytes(d.downloaded_bytes), d.progress_percent)),
                kv("Transfer rate", if downloading { format::rate(d.speed_bytes_per_sec) } else { String::new() }),
            ]
            .spacing(5)
            .width(Length::FillPortion(1))
            .into(),
            column![
                kv("File size", format::size(d.total_bytes)),
                kv("Time left", if downloading { format::eta(d.eta_seconds) } else { String::new() }),
                kv("Resume capability", resume),
            ]
            .spacing(5)
            .width(Length::FillPortion(1))
            .into(),
        ])
        .spacing(16);

        // A single progress bar, with "x of y" on the end side.
        let progress = i18n::row(vec![
            container(crate::ui::view::big_progress(p, d)).width(Length::Fill).into(),
            text(if d.total_bytes > 0 {
                format!("{} of {}", format::bytes(d.downloaded_bytes), format::bytes(d.total_bytes))
            } else {
                format::bytes(d.downloaded_bytes)
            })
            .size(11)
            .color(p.muted)
            .width(Length::Fixed(150.0))
            .align_x(i18n::align_x())
            .into(),
        ])
        .spacing(10)
        .align_y(Alignment::Center);

        let details = self.prefs.progress_details;
        let mut col = column![header, horizontal_rule(1), grid, progress].spacing(12);
        if let Some(err) = &d.error_message {
            col = col.push(text(format!("Error: {}", err)).size(12).color(p.danger));
            col = col.push_maybe(self.get_yt_dlp_button(Some(err)));
        }
        col = col.push(
            i18n::row(vec![
                button(
                    i18n::row(vec![
                        icon(if details { "\u{E70E}" } else { "\u{E70D}" }, 9.0, p.text).into(),
                        text(if details { "Hide details" } else { "Show details" }).size(11.5).into(),
                    ])
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([3, 8])
                .on_press(Message::ToggleProgressDetails)
                .style(flat_button(p, false))
                .into(),
                horizontal_space().into(),
                text(if downloading && connections > 0 { format!("{} connection(s)", connections) } else { String::new() })
                    .size(11)
                    .color(p.muted)
                    .into(),
            ])
            .align_y(Alignment::Center),
        );
        if details {
            let more = column![
                kv("Saved to", d.destination.clone()),
                kv("Type", category.label().to_string()),
                kv("Added", format::datetime(meta.map(|m| m.added_at))),
                kv("Last try", format::datetime(meta.and_then(|m| m.last_try_at))),
            ]
            .spacing(4);
            col = col
                .push(text(tr("Start positions and download progress by connections")).shaping(i18n::shaping()).size(11).color(p.muted).align_x(i18n::align_x()))
                .push(self.segment_map(d))
                .push(scrollable(self.view_connections(d)).height(Length::Fixed(120.0)))
                .push(horizontal_rule(1))
                .push(more);
        }

        // Footer: transfer controls on the start side, file actions on the end side.
        let done = d.status == DownloadStatus::Completed;
        let toggle = match d.status {
            DownloadStatus::Downloading => button(text(tr("Pause")).shaping(i18n::shaping()).size(12)).padding([6, 18]).on_press(Message::PauseOne(d.id)),
            DownloadStatus::Completed => button(text(tr("Resume")).shaping(i18n::shaping()).size(12)).padding([6, 18]),
            _ => button(text(tr("Resume")).shaping(i18n::shaping()).size(12)).padding([6, 18]).on_press(Message::ResumeOne(d.id)),
        }
        .style(primary_button(p));
        let footer = self.button_row(680.0, vec![
            toggle.into(),
            button(text(tr(if done { "Remove" } else { "Cancel" })).shaping(i18n::shaping()).size(12))
                .padding([6, 14])
                .on_press(Message::RemoveOne(d.id))
                .style(secondary_button(p))
                .into(),
            horizontal_space().into(),
            button(text(tr("Open")).shaping(i18n::shaping()).size(12)).padding([6, 12]).on_press_maybe(done.then_some(Message::OpenFile)).style(secondary_button(p)).into(),
            button(text(tr("Open folder")).shaping(i18n::shaping()).size(12)).padding([6, 12]).on_press(Message::OpenFolder).style(secondary_button(p)).into(),
            button(text(tr("Copy address")).shaping(i18n::shaping()).size(12)).padding([6, 12]).on_press(Message::CopyUrls).style(secondary_button(p)).into(),
            button(text(tr("SHA-256")).shaping(i18n::shaping()).size(12)).padding([6, 12]).on_press_maybe(done.then_some(Message::ShowSha256(d.id))).style(secondary_button(p)).into(),
            button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ]);
        self.dialog_frame_icon(
            category.glyph(),
            format!("{:.0}%  {}", d.progress_percent, d.filename),
            680.0,
            col.into(),
            footer,
        )
    }

    fn dialog_complete(&self, id: i64) -> Element<'_, Message> {
        let p = self.palette;
        let Some(d) = self.find(id) else {
            return self.dialog_about();
        };
        let field = |label: &'static str, value: String| {
            column![
                text(tr(label)).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
                container(text(value).size(11.5).wrapping(Wrapping::Glyph).align_x(i18n::align_x()))
                    .padding([4, 8])
                    .width(Length::Fill)
                    .align_x(i18n::align_x())
                    .style(move |_t| container::Style {
                        background: Some(Background::Color(p.panel)),
                        text_color: Some(p.text),
                        border: Border { color: p.border, width: 1.0, radius: 3.0.into() },
                        ..Default::default()
                    }),
            ]
            .spacing(3)
            .align_x(i18n::align_x())
        };
        let body = column![
            i18n::row(vec![
                icon(FileCategory::from_filename(&d.filename).glyph(), 28.0, p.text).into(),
                column![
                    text(d.filename.clone()).size(13).align_x(i18n::align_x()),
                    text(format!("Downloaded {} ({} bytes).", format::size(d.total_bytes), d.total_bytes)).size(11.5).color(p.muted),
                ]
                .spacing(2)
                .align_x(i18n::align_x())
                .into(),
            ])
            .spacing(12)
            .align_y(Alignment::Center),
            field("Address", d.url.clone()),
            field("The file was saved as", d.destination.clone()),
            i18n::check(tr("Don't show this dialog again"), self.complete_dont_show, Message::CompleteDontShow, 13.0, 11.5),
        ]
        .spacing(10)
        .align_x(i18n::align_x());
        let footer = i18n::row(vec![
            button(text(tr("Open")).shaping(i18n::shaping()).size(12)).padding([6, 18]).on_press(Message::OpenFile).style(primary_button(p)).into(),
            button(text(tr("Open folder")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::OpenFolder).style(secondary_button(p)).into(),
            horizontal_space().into(),
            button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 18]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ])
        .spacing(8);
        self.dialog_frame_icon("", "Download complete".into(), 520.0, body.into(), footer.into())
    }

    fn dialog_category(&self, ids: &[crate::model::DownloadId]) -> Element<'_, Message> {
        let p = self.palette;
        let cats = self.queue_manager.torrent_settings().categories;
        let current = ids.first().and_then(|id| self.queue_manager.category_of(*id));
        let mut list = column![
            button(container(text(tr("No category")).shaping(i18n::shaping()).size(12).align_x(i18n::align_x())).width(Length::Fill).align_x(i18n::align_x())).width(Length::Fill).padding([4, 10]).on_press(Message::SetCategory(None)).style(flat_button(p, current.is_none())),
        ]
        .spacing(2);
        for c in &cats {
            let on = current.as_deref() == Some(c.name.as_str());
            list = list.push(
                i18n::row(vec![
                    button(
                        column![
                            text(c.name.clone()).size(12).align_x(i18n::align_x()),
                            text(if c.save_path.is_empty() { "default folder".to_string() } else { c.save_path.clone() }).size(10.5).color(p.muted),
                        ]
                        .spacing(1)
                        .align_x(i18n::align_x()),
                    )
                    .width(Length::Fill)
                    .padding([4, 10])
                    .on_press(Message::SetCategory(Some(c.name.clone())))
                    .style(flat_button(p, on))
                    .into(),
                    button(text(tr("Delete")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::CatRemove(c.name.clone())).style(secondary_button(p)).into(),
                ])
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        let body = column![
            text(format!("Pick a category for {} item(s). Click one to apply.", ids.len())).size(12).color(p.muted),
            scrollable(list).height(self.fit(220.0)),
            i18n::check(tr("Move a torrent's files to the category's folder"), self.cat_move, Message::CatMove, 14.0, 12.0),
            horizontal_rule(1),
            text(tr("New category")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            i18n::row(vec![
                text_input("Name, e.g. Linux", &self.cat_name).on_input(Message::CatName).padding([5, 8]).size(12).width(Length::Fixed(160.0)).style(input_style(p)).into(),
                text_input("Save folder (optional), e.g. D:\\Torrents\\Linux", &self.cat_folder).on_input(Message::CatFolder).padding([5, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([5, 12]).on_press(Message::CatAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
        ]
        .spacing(10)
        .align_x(i18n::align_x());
        let footer = i18n::row(vec![horizontal_space().into(), button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into()]);
        self.dialog_frame_icon("\u{E8B7}", "Category".into(), 560.0, body.into(), footer.into())
    }

    /// The Link Grabber tab of the main window.
    pub(super) fn link_grabber_panel(&self) -> Element<'_, Message> {
        use crate::constants::LinkState;
        let p = self.palette;
        let g = &self.link_grabber;
        let mut body = column![
            text(tr("Paste links (or use Import for .crawljob / link lists). Websites' Click'n'Load buttons also land here.")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            text_editor(&g.input)
                .placeholder("https://example.com/file.part1.rar\nhttps://example.com/downloads (a web page: its files and videos are found for you)")
                .on_action(Message::LgAction)
                // Once links are listed, a small window needs the room for them.
                .height(Length::Fixed(if g.rows.is_empty() || self.room().height >= 600.0 { 80.0 } else { 42.0 }))
                .size(11.5),
            i18n::row(vec![
                button(text(if g.busy { "Checking…" } else { "Check links" }).size(12)).padding([5, 14]).on_press_maybe((!g.busy).then_some(Message::LgCheck)).style(primary_button(p)).into(),
                button(text(tr("Import…")).shaping(i18n::shaping()).size(12)).padding([5, 12]).on_press(Message::LgImport).style(secondary_button(p)).into(),
                button(text(tr("Clear")).shaping(i18n::shaping()).size(12)).padding([5, 12]).on_press(Message::LgClear).style(secondary_button(p)).into(),
                horizontal_space().into(),
                text(format!("{} link(s)", g.rows.len())).size(11.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        if let Some(e) = &g.error {
            body = body.push(text(e.clone()).size(11.5).color(p.danger));
        }
        let types = g.types();
        if types.len() > 1 {
            let chip = |label: String, on: bool, only: Option<format::FileCategory>| -> Element<'_, Message> {
                let b = button(text(label).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::LgOnly(only));
                if on { b.style(primary_button(p)) } else { b.style(secondary_button(p)) }.into()
            };
            let mut chips = vec![chip(format!("{} ({})", tr("All"), g.rows.len()), g.only.is_none(), None)];
            chips.extend(types.into_iter().map(|(c, n)| chip(format!("{} ({})", tr(c.label()), n), g.only == Some(c), Some(c))));
            body = body.push(iced::widget::Row::with_children(chips).spacing(6).wrap());
        }
        let short = self.room().height < 440.0;
        // Rows grouped by package.
        let mut packages: Vec<String> = Vec::new();
        for (l, _) in g.rows.iter().filter(|(l, _)| g.shows(l)) {
            if !packages.contains(&l.package) {
                packages.push(l.package.clone());
            }
        }
        let videos = g.rows.iter().filter(|(l, _)| l.video.is_some()).count();
        let mut list = column![].spacing(2).align_x(i18n::align_x());
        for pkg in &packages {
            let n = g.rows.iter().filter(|(l, _)| &l.package == pkg && g.shows(l)).count();
            list = list.push(i18n::row(vec![icon("\u{E8B7}", 12.0, p.muted).into(), text(format!("{}  ({} file(s))", pkg, n)).size(12).into()]).spacing(6).align_y(Alignment::Center));
            for (i, (l, on)) in g.rows.iter().enumerate().filter(|(_, (l, _))| &l.package == pkg && g.shows(l)) {
                let (state, color) = match l.state {
                    LinkState::Online => ("online", p.accent),
                    LinkState::Offline => ("offline", p.danger),
                    LinkState::Unknown => ("not checked", p.muted),
                };
                list = list.push(
                    i18n::row(vec![
                        Space::with_width(Length::Fixed(18.0)).into(),
                        checkbox("", *on).spacing(0).on_toggle(move |b| Message::LgToggle(i, b)).size(14).into(),
                        text(l.filename.clone()).size(11.5).width(Length::Fill).wrapping(Wrapping::Glyph).align_x(i18n::align_x()).into(),
                        text(l.size.map(format::bytes).unwrap_or_else(|| "–".into())).size(11.5).width(Length::Fixed(80.0)).align_x(i18n::align_x()).into(),
                        text(l.host.clone()).size(11).color(p.muted).width(Length::Fixed(130.0)).align_x(i18n::align_x()).into(),
                        text(state).size(11).color(color).width(Length::Fixed(70.0)).align_x(i18n::align_x()).into(),
                    ])
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
                if let Some(err) = &l.error {
                    list = list.push(
                        i18n::row(vec![
                            Space::with_width(Length::Fixed(40.0)).into(),
                            text(err.clone()).size(10.5).color(p.danger).width(Length::Fill).align_x(i18n::align_x()).into(),
                        ])
                        .push_maybe(self.get_yt_dlp_button(Some(err)))
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                if let Some(choice) = l.video {
                    use crate::constants::{VideoChoice, VideoFormat, VideoQuality};
                    let mut line: Vec<Element<'_, Message>> = vec![
                        Space::with_width(Length::Fixed(40.0)).into(),
                        pick_list(VideoFormat::ALL, Some(choice.format), move |format| Message::LgVideo(i, VideoChoice { format, ..choice })).text_size(11).padding([2, 8]).into(),
                    ];
                    if !choice.format.is_audio() {
                        let mut steps = VideoQuality::up_to(l.best_height);
                        if !steps.contains(&choice.quality) {
                            steps.insert(1, choice.quality); // a limit from Options, or above this video's best
                        }
                        line.push(pick_list(steps, Some(choice.quality), move |quality| Message::LgVideo(i, VideoChoice { quality, ..choice })).text_size(11).padding([2, 8]).into());
                    }
                    if videos > 1 {
                        line.push(button(text(tr("Apply to all videos")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::LgVideoAll(i)).style(secondary_button(p)).into());
                    }
                    if l.best_height > 0 && !choice.format.is_audio() {
                        line.push(text(format!("{} {}", tr("Best here:"), VideoQuality(l.best_height))).size(10.5).color(p.muted).into());
                    }
                    list = list.push(i18n::row(line).spacing(6).align_y(Alignment::Center));
                }
                if !l.folder.is_empty() {
                    list = list.push(i18n::row(vec![Space::with_width(Length::Fixed(40.0)).into(), text(format!("rule folder: {}", l.folder)).size(10.5).color(p.muted).into()]));
                }
            }
        }
        body = body.push(horizontal_rule(1)).push(if short { list.into() } else { Element::from(scrollable(beside_scrollbar(list)).height(Length::Fill)) }).push(
            i18n::row(vec![
                text(tr("Save to")).shaping(i18n::shaping()).size(12).into(),
                text_input("folder", &g.folder).on_input(Message::LgFolder).padding([4, 8]).size(12).style(input_style(p)).into(),
                pick_list(&self.prefs.recent_folders[..], None::<String>, Message::LgFolder).placeholder("Recent").text_size(11.5).padding([3, 8]).into(),
                text(tr("\\<package>")).shaping(i18n::shaping()).size(11).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
        );
        let picked = g.picked();
        if let Some(at) = g.auto_confirm_at {
            let left = at.saturating_duration_since(std::time::Instant::now()).as_secs() + 1;
            body = body.push(
                i18n::row(vec![
                    text(format!("Starting the ticked links in {} s", left)).size(11.5).color(p.muted).into(),
                    button(text(tr("Cancel")).shaping(i18n::shaping()).size(11)).padding([2, 10]).on_press(Message::LgCancelAutoConfirm).style(secondary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let footer = i18n::row(vec![
            button(text(tr("Select all")).shaping(i18n::shaping()).size(11)).padding([4, 10]).on_press(Message::LgAll(true)).style(secondary_button(p)).into(),
            button(text(tr("None")).shaping(i18n::shaping()).size(11)).padding([4, 10]).on_press(Message::LgAll(false)).style(secondary_button(p)).into(),
            horizontal_space().into(),
            button(text(format!("Add {} (later)", picked)).size(12)).padding([6, 12]).on_press_maybe((picked > 0).then_some(Message::LgAdd(false))).style(secondary_button(p)).into(),
            button(text(format!("Start {}", picked)).size(12)).padding([6, 14]).on_press_maybe((picked > 0).then_some(Message::LgAdd(true))).style(primary_button(p)).into(),
        ])
        .spacing(8)
        .align_y(Alignment::Center);
        // Too little height for a list of its own: the whole panel scrolls.
        let body: Element<'_, Message> = if short { scrollable(beside_scrollbar(body)).height(Length::Fill).into() } else { body.height(Length::Fill).into() };
        container(column![body, horizontal_rule(1), footer].spacing(8)).padding([10, 14]).height(Length::Fill).into()
    }

    /// Rename / Edit address: one text box.
    fn dialog_prompt(&self, kind: crate::ui::app::PromptKind) -> Element<'_, Message> {
        let p = self.palette;
        let (title, label) = match kind {
            crate::ui::app::PromptKind::Rename => ("Rename", "New file name"),
            crate::ui::app::PromptKind::EditAddress => ("Edit address", "New address (the same file from another link)"),
            crate::ui::app::PromptKind::Comment => ("Comment", "A note for this download (search finds it)"),
            crate::ui::app::PromptKind::ArchivePassword => ("Archive password", "None of the saved passwords opened this archive. Password:"),
            crate::ui::app::PromptKind::SpeedLimit => ("Speed limit", "KB/s for this download (0 = only the global limit)"),
            crate::ui::app::PromptKind::RemoteAddress => ("Another computer's RIDE", "Its address (e.g. 192.168.1.20); its web interface must be on (Options › Web interface)"),
        };
        let body = column![
            text(tr(label)).shaping(i18n::shaping()).size(12).color(p.muted).align_x(i18n::align_x()),
            text_input("", &self.prompt_input).on_input(Message::PromptInput).on_submit(Message::PromptOk).padding([6, 8]).size(12.5).style(input_style(p)),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        self.dialog_frame(title.into(), 520.0, body.into(), self.footer("OK", Some(Message::PromptOk), false))
    }

    fn dialog_text_view<'a>(&'a self, title: &'a str, body: &'a str) -> Element<'a, Message> {
        let p = self.palette;
        let content = scrollable(text(body).size(11.5).font(iced::Font::MONOSPACE).color(p.text)).height(self.fit(380.0));
        self.dialog_frame(title.to_string(), 720.0, column![content].into(), self.footer("Close", Some(Message::CloseDialog), false))
    }

    fn dialog_confirm_exit(&self) -> Element<'_, Message> {
        let p = self.palette;
        let n = self.downloads.iter().filter(|d| d.status == crate::model::DownloadStatus::Downloading).count();
        let body = column![
            text(format!("{} file(s) are still downloading. They continue the next time you start the app if the server allows it.", n)).size(12.5).align_x(i18n::align_x()),
            text(tr("Options › Advanced can turn this question off.")).shaping(i18n::shaping()).size(11).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        self.dialog_frame("Exit RIDE?".into(), 460.0, body.into(), self.footer("Exit", Some(Message::ExitNow), false))
    }

    fn options_advanced_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = &self.settings;
        let small = |t: String| text(t).size(12).shaping(i18n::shaping()).align_x(i18n::align_x());
        let num = |label: &'static str, value: String, hint: &'static str, on: fn(String) -> Message| {
            i18n::row(vec![
                text(tr(label)).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("0", &value).on_input(on).padding([4, 8]).size(12).width(Length::Fixed(80.0)).style(input_style(p)).into(),
                text(tr(hint)).shaping(i18n::shaping()).size(10.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center)
        };
        let toggle = |label: &'static str, on: bool, which: crate::ui::app::SettingToggle| {
            i18n::check(tr(label), on, move |v| Message::ToggleSetting(which, v), 14.0, 12.0)
        };
        let rule_list = |rules: &[crate::config::ReplaceRule], remove: fn(usize) -> Message| {
            let mut c = column![].spacing(4).align_x(i18n::align_x());
            for (i, r) in rules.iter().enumerate() {
                c = c.push(
                    i18n::row(vec![
                        small(r.pattern.clone()).width(Length::Fixed(220.0)).into(),
                        small(format!("→ {}", r.replacement)).width(Length::Fill).into(),
                        button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(remove(i)).style(secondary_button(p)).into(),
                    ])
                    .spacing(8)
                    .align_y(Alignment::Center),
                );
            }
            c
        };
        let mut skips = column![].spacing(4).align_x(i18n::align_x());
        for (i, sk) in s.extraction.skip_patterns.iter().enumerate() {
            skips = skips.push(i18n::row(vec![small(sk.clone()).width(Length::Fill).into(), button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::SkipRemove(i)).style(secondary_button(p)).into()]).spacing(8).align_y(Alignment::Center));
        }
        let ff = crate::services::ffmpeg_program(&s.ffmpeg_path);
        use crate::ui::app::{NumberSetting as N, SettingToggle as T};
        let numb = |label: &'static str, value: u32, hint: &'static str, which: N| {
            i18n::row(vec![
                text(tr(label)).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("0", &value.to_string()).on_input(move |v| Message::SetNumber(which, v)).padding([4, 8]).size(12).width(Length::Fixed(80.0)).style(input_style(p)).into(),
                text(hint).size(10.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center)
        };
        let battery = crate::services::PlatformServiceTrait::battery(&crate::services::PlatformServiceImpl);
        column![
            text(tr("Notifications")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            toggle("When a download is added", s.notify_added, T::NotifyAdded),
            toggle("When a download finishes", s.notify_finished, T::NotifyFinished),
            toggle("When a download fails", s.notify_failed, T::NotifyFailed),
            horizontal_rule(1),
            text(tr("Power and safety")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            numb("Don't start downloads on battery below", s.min_battery_percent, "% (0 = no limit)", N::MinBattery),
            text(match battery { Some((pct, on)) => format!("Battery now: {}%{}", pct, if on { ", not charging" } else { ", plugged in" }), None => "No battery found".into() }).size(10.5).color(p.muted),
            toggle("Ask before quitting while files are downloading", s.confirm_exit_downloading, T::ConfirmExit),
            i18n::row(vec![
                numb("Back up the download list every", s.backup_minutes, "minutes (0 = never; 5 kept)", N::BackupMinutes).into(),
                button(text(tr("Back up now")).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::BackupNow).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("Connection")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            i18n::row(vec![
                text(tr("Proxy script (PAC)")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("http://wpad/proxy.pac, or auto", &s.proxy.pac_url).on_input(Message::SetPacUrl).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(tr("The script picks a proxy for each download (Windows); site rules come first.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
            numb("Wait for a server to answer", s.connect_timeout_secs, "seconds", N::ConnectTimeout),
            numb("Give up when no data arrives for", s.read_timeout_secs, "seconds", N::ReadTimeout),
            i18n::row(vec![
                text(tr("Internet protocol")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                pick_list(&crate::constants::IpVersion::ALL[..], Some(s.ip_version), Message::SetIpVersion).text_size(12).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("Video sites")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            i18n::row(vec![
                text(tr("Save as")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                pick_list(&crate::constants::VideoFormat::ALL[..], Some(s.video_format), Message::SetVideoFormat).text_size(12).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            numb("Highest resolution", s.video_max_height, "pixels high, e.g. 1080 (0 = best)", N::VideoMaxHeight),
            numb("Convert to MP3 at", s.mp3_bitrate_kbps, "kbit/s", N::Mp3Bitrate),
            i18n::row(vec![
                text(tr("Subtitles (languages)")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("en,hi (empty = none)", &s.video_subtitles).on_input(Message::SetSubtitles).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("More downloads, reconnect, silent mode")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            numb("Start more downloads while the total is below", s.extra_when_below_kbps, "KB/s (0 = off)", N::ExtraBelowKbps),
            numb("… at most this many more", s.extra_downloads, "", N::ExtraDownloads),
            toggle("Reconnect (new IP) when a server says \"too many requests\", then retry", s.auto_reconnect, T::AutoReconnect),
            toggle("Silent mode while the window is hidden in the tray", s.silent_when_hidden, T::SilentWhenHidden),
            toggle("Ask for the password when no saved one opens an archive", s.ask_archive_password, T::AskArchivePassword),
            text(tr("Link filter: start a pattern with ! to always keep matching links (an exception).")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
            horizontal_rule(1),
            toggle("Link grabber: one package per site", s.link_grabber.split_by_host, T::SplitByHost),
            toggle("Link grabber: save archive passwords found in pasted text (\"Password: …\")", !s.link_grabber.skip_password_search, T::SearchPasswords),
            i18n::row(vec![
                text(tr("Extraction: if a file exists")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                pick_list(&crate::constants::ExtractExists::ALL[..], Some(s.extraction.if_exists), Message::SetExtractExists).text_size(12).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            toggle("Extract at low priority (keeps the computer responsive)", s.extraction.low_priority, T::ExtractLowPriority),
            i18n::check(tr("No extra folder when the archive holds a single file or folder"), s.extraction.flatten_single, |v| Message::ToggleExtract(0, v), 14.0, 12.0),
            i18n::check(tr("Deleted archives go to the Recycle Bin"), s.extraction.to_recycle_bin, |v| Message::ToggleExtract(1, v), 14.0, 12.0),
            i18n::row(vec![
                text(tr("Extraction folder name")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("{package}  ({archive}, {date})", &s.extraction.sub_path).on_input(Message::SetSubPath).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(tr("Archives inside archives to leave packed (e.g. *.exe.zip)")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            {
                let mut c = column![].spacing(4).align_x(i18n::align_x());
                for (i, sk) in s.extraction.deep_skip_patterns.iter().enumerate() {
                    c = c.push(i18n::row(vec![small(sk.clone()).width(Length::Fill).into(), button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::DeepSkipRemove(i)).style(secondary_button(p)).into()]).spacing(8).align_y(Alignment::Center));
                }
                c
            },
            i18n::row(vec![
                text_input("*.exe.zip", &self.deep_skip_input).on_input(Message::DeepSkipInput).on_submit(Message::DeepSkipAdd).padding([4, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::DeepSkipAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6),
            text(tr("Folders can use %server%, %date%, %year%, %month%, %day% and %content_type%.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
            horizontal_rule(1),
            text(tr("Site rules (own user agent and proxy per site)")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            {
                let mut c = column![].spacing(4).align_x(i18n::align_x());
                for (i, r) in s.site_rules.iter().enumerate() {
                    c = c.push(i18n::row(vec![
                        small(r.pattern.clone()).width(Length::Fixed(160.0)).into(),
                        small(format!("agent: {}  proxy: {}", if r.user_agent.is_empty() { "normal" } else { &r.user_agent }, if r.proxy.is_empty() { "normal" } else { &r.proxy })).width(Length::Fill).into(),
                        button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::SiteRuleRemove(i)).style(secondary_button(p)).into(),
                    ]).spacing(8).align_y(Alignment::Center));
                }
                c
            },
            i18n::row(vec![
                text_input("*.example.com", &self.site_from).on_input(Message::SiteFrom).padding([4, 8]).size(12).width(Length::Fixed(150.0)).style(input_style(p)).into(),
                text_input("user agent (optional)", &self.site_ua).on_input(Message::SiteUa).padding([4, 8]).size(12).style(input_style(p)).into(),
                text_input("proxy: socks5://h:1080, direct", &self.site_proxy).on_input(Message::SiteProxy).padding([4, 8]).size(12).width(Length::Fixed(190.0)).style(input_style(p)).into(),
                text_input("cookies (sign-in)", &self.site_cookies).on_input(Message::SiteCookies).padding([4, 8]).size(12).width(Length::Fixed(130.0)).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::SiteRuleAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("Crawler rules (Link Grabber)")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            {
                let mut c = column![].spacing(4).align_x(i18n::align_x());
                for (i, r) in s.link_grabber.crawler_rules.iter().enumerate() {
                    c = c.push(i18n::row(vec![
                        small(r.pattern.clone()).width(Length::Fixed(220.0)).into(),
                        small(format!("{}{}", r.action, if r.file_types.is_empty() { String::new() } else { format!(" ({})", r.file_types) })).width(Length::Fill).into(),
                        button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::CrawlRuleRemove(i)).style(secondary_button(p)).into(),
                    ]).spacing(8).align_y(Alignment::Center));
                }
                c
            },
            i18n::row(vec![
                text_input("https://site.example/album/*", &self.crawl_from).on_input(Message::CrawlFrom).padding([4, 8]).size(12).style(input_style(p)).into(),
                pick_list(&crate::constants::CrawlAction::ALL[..], Some(self.crawl_action), Message::CrawlActionPicked).text_size(11.5).into(),
                text_input("types: zip mp4", &self.crawl_types).on_input(Message::CrawlTypes).padding([4, 8]).size(12).width(Length::Fixed(110.0)).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::CrawlRuleAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("Site grabber projects (scanned again, new files added)")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            {
                let mut c = column![].spacing(4).align_x(i18n::align_x());
                for (i, pr) in s.grabber_projects.iter().enumerate() {
                    c = c.push(i18n::row(vec![
                        small(format!("{}  (depth {}, every {} h)", pr.url, pr.depth, pr.every_hours)).width(Length::Fill).into(),
                        button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::ProjectRemove(i)).style(secondary_button(p)).into(),
                    ]).spacing(8).align_y(Alignment::Center));
                }
                if s.grabber_projects.is_empty() {
                    c = c.push(text(tr("None yet: Site grabber › Save as project.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()));
                }
                c
            },
            horizontal_rule(1),
            i18n::row(vec![
                text(tr("Reconnect: type upnp as the reconnect command to use the router's UPnP.")).shaping(i18n::shaping()).size(11.5).color(p.muted).width(Length::Fill).align_x(i18n::align_x()).into(),
                button(text(tr("Find router")).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::FindRouter).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("Keyboard shortcuts (Ctrl + letter)")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            {
                let mut c = column![].spacing(4).align_x(i18n::align_x());
                for (id, label, default) in crate::ui::app::SHORTCUT_ACTIONS {
                    let cur = self.prefs.shortcuts.get(id).cloned().unwrap_or_else(|| default.to_string());
                    c = c.push(i18n::row(vec![
                        text(tr(label)).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                        text(tr("Ctrl +")).shaping(i18n::shaping()).size(11.5).color(p.muted).into(),
                        text_input("", &cur).on_input(move |v| Message::SetShortcut(id, v)).padding([3, 6]).size(12).width(Length::Fixed(44.0)).style(input_style(p)).into(),
                    ]).spacing(8).align_y(Alignment::Center));
                }
                c
            },
            i18n::row(vec![
                text(tr("Hide menu items")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("labels, separated by commas", &self.prefs.hidden_menu_items.join(", ")).on_input(Message::SetHiddenMenu).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Language")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                pick_list(
                    crate::ui::i18n::languages().iter().map(|c| crate::ui::i18n::display_name(c)).collect::<Vec<_>>(),
                    Some(crate::ui::i18n::display_name(&self.prefs.language)),
                    Message::SetLanguage,
                ).text_size(12).into(),
                button(text(tr("Export language template")).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::ExportLanguageTemplate).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Row height")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("22", &self.prefs.row_height.to_string()).on_input(Message::SetRowHeight).padding([4, 8]).size(12).width(Length::Fixed(80.0)).style(input_style(p)).into(),
                text(tr("pixels (18–40)")).shaping(i18n::shaping()).size(10.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::row(vec![
                text(tr("Look for updates every")).shaping(i18n::shaping()).size(12).width(Length::Fixed(230.0)).align_x(i18n::align_x()).into(),
                text_input("24", &self.prefs.update_every_hours.to_string()).on_input(Message::SetUpdateHours).padding([4, 8]).size(12).width(Length::Fixed(80.0)).style(input_style(p)).into(),
                text(tr("hours while running (0 = only at start)")).shaping(i18n::shaping()).size(10.5).color(p.muted).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            i18n::check(tr("Show each site's icon next to its downloads"), self.prefs.show_site_icons, |_| Message::ToggleSiteIcons, 14.0, 12.0),
            text(format!("Zoom {}% (View › Zoom, Ctrl + = / - / 0)", (self.prefs.ui_scale * 100.0).round())).size(10.5).color(p.muted),
            horizontal_rule(1),
            text(tr("Logs")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            numb("Delete log files older than", s.log_keep_days, "days", N::LogDays),
            toggle("Detailed logs (for problem reports; applies after a restart)", s.debug_log, T::DebugLog),
            horizontal_rule(1),
            text(tr("Downloads")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            num("Most downloads from one site at once", s.max_downloads_per_host.to_string(), "0 = no limit", Message::SetPerHost),
            num("Don't start when free disk space is below", s.min_free_space_mb.to_string(), "MB", Message::SetMinFree),
            toggle("Give finished files the date the server reports", s.keep_server_date, T::KeepServerDate),
            toggle("Resume unfinished downloads when the app starts", s.auto_start_on_launch, T::AutoStartOnLaunch),
            toggle("Remove downloads from the list when they finish (files stay)", s.remove_when_finished, T::RemoveWhenFinished),
            toggle("Silent mode: no windows or sounds when downloads start or finish", s.silent_mode, T::SilentMode),
            horizontal_rule(1),
            text(tr("Link grabber")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            num("Start checked links by themselves after", s.link_grabber.auto_confirm_seconds.to_string(), "seconds (0 = off)", Message::SetAutoConfirm),
            text(tr("Address rewrite: change links before they are checked (regular expressions).")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            rule_list(&s.link_grabber.url_rewrite, Message::RewriteRemove),
            text(tr("File names: change names of new downloads (regular expressions).")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            rule_list(&s.filename_rules, Message::NameRuleRemove),
            i18n::row(vec![
                text_input("pattern, e.g. ^http://", &self.rule_from).on_input(Message::RuleFrom).padding([4, 8]).size(12).style(input_style(p)).into(),
                text_input("replace with, e.g. https://", &self.rule_to).on_input(Message::RuleTo).padding([4, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Add to addresses")).shaping(i18n::shaping()).size(11)).padding([4, 10]).on_press(Message::RewriteAdd).style(secondary_button(p)).into(),
                button(text(tr("Add to file names")).shaping(i18n::shaping()).size(11)).padding([4, 10]).on_press(Message::NameRuleAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("Archives")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            toggle("Also extract archives found inside archives", s.extraction.deep, T::DeepExtraction),
            toggle("Delete .nfo / .sfv files of the package after extracting", s.extraction.delete_info_files, T::DeleteInfoFiles),
            text(tr("Leave these files out when extracting (e.g. *.txt)")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            skips,
            i18n::row(vec![
                text_input("*.url", &self.skip_input).on_input(Message::SkipInput).on_submit(Message::SkipAdd).padding([4, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::SkipAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6),
            i18n::row(vec![
                text(tr("Extract into")).shaping(i18n::shaping()).size(12).width(Length::Fixed(90.0)).align_x(i18n::align_x()).into(),
                text_input("next to the archive", &s.extraction.custom_folder).on_input(Message::ExtractFolder).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            text(tr("FFmpeg (joins video and audio, converts streams)")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            i18n::row(vec![
                text_input("found automatically", &s.ffmpeg_path).on_input(Message::SetFfmpegPath).padding([4, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Get FFmpeg")).shaping(i18n::shaping()).size(11)).padding([4, 10]).on_press(Message::GetTool(HelperTool::Ffmpeg)).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(if ff == "ffmpeg" { "Using ffmpeg from the system PATH (if installed)".to_string() } else { format!("Using {}", ff) }).size(10.5).color(p.muted),
            text(tr("Changes on this page are saved right away.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(10)
        .align_x(i18n::align_x())
        .into()
    }

    fn options_link_rules_page(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = &self.settings;
        let small = |t: String| text(t).size(12).shaping(i18n::shaping()).align_x(i18n::align_x());
        let mut rules = column![text(tr("Packagizer: files whose name matches go to that folder (first match wins).")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x())].spacing(4).align_x(i18n::align_x());
        for (i, r) in s.link_grabber.packagizer.iter().enumerate() {
            rules = rules.push(
                i18n::row(vec![
                    small(r.pattern.clone()).width(Length::Fixed(160.0)).into(),
                    small(format!("→ {}{}{}", r.folder, if r.host.is_empty() { String::new() } else { format!("  (only {})", r.host) }, if r.rename.is_empty() { String::new() } else { format!("  rename {}", r.rename) })).width(Length::Fill).into(),
                    button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::RuleRemove(i)).style(secondary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        rules = rules.push(
            i18n::row(vec![
                text_input("*.iso", &self.rule_pattern).on_input(Message::RulePattern).padding([4, 8]).size(12).width(Length::Fixed(160.0)).style(input_style(p)).into(),
                text_input("D:\\ISOs", &self.rule_folder).on_input(Message::RuleFolder).on_submit(Message::RuleAdd).padding([4, 8]).size(12).style(input_style(p)).into(),
                text_input("only site (optional)", &self.rule_host).on_input(Message::RuleHost).padding([4, 8]).size(12).width(Length::Fixed(130.0)).style(input_style(p)).into(),
                text_input("rename {name}.{ext}", &self.rule_rename).on_input(Message::RuleRename).padding([4, 8]).size(12).width(Length::Fixed(140.0)).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::RuleAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
        );
        let mut filters = column![text(tr("Link filter: links matching these patterns are left out (e.g. */ads/*).")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x())].spacing(4).align_x(i18n::align_x());
        for (i, f) in s.link_grabber.link_filter.iter().enumerate() {
            filters = filters.push(i18n::row(vec![small(f.clone()).width(Length::Fill).into(), button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::FilterRemove(i)).style(secondary_button(p)).into()]).spacing(8).align_y(Alignment::Center));
        }
        filters = filters.push(
            i18n::row(vec![
                text_input("*/ads/*", &self.filter_input).on_input(Message::FilterInput).on_submit(Message::FilterAdd).padding([4, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::FilterAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6),
        );
        let mut pws = column![].spacing(4).align_x(i18n::align_x());
        for (i, _) in s.extraction.passwords.iter().enumerate() {
            pws = pws.push(i18n::row(vec![small(format!("Password {}  ••••••", i + 1)).width(Length::Fill).into(), button(text(tr("Remove")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::PasswordRemove(i)).style(secondary_button(p)).into()]).spacing(8).align_y(Alignment::Center));
        }
        let seven = crate::services::ExtractServiceImpl::seven_zip(&s.extraction);
        column![
            rules,
            horizontal_rule(1),
            filters,
            horizontal_rule(1),
            text(tr("Archives")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            i18n::check(tr("Extract archives when they finish (zip, rar, 7z, tar; multi-part too)"), s.extraction.enabled, Message::ExtractEnabled, 14.0, 12.0),
            i18n::check(tr("Into a folder named after the archive"), s.extraction.into_subfolder, Message::ExtractSubfolder, 14.0, 12.0),
            i18n::check(tr("Delete the archive (all parts) after extracting"), s.extraction.delete_after, Message::ExtractDelete, 14.0, 12.0),
            i18n::row(vec![
                text(tr("7-Zip")).shaping(i18n::shaping()).size(12).width(Length::Fixed(60.0)).align_x(i18n::align_x()).into(),
                text_input("found automatically", &s.extraction.seven_zip_path).on_input(Message::SevenZipPath).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(match seven { Some(p7) => format!("Using {}", p7.display()), None => "7-Zip not found: only .zip files can be extracted".into() }).size(10.5).color(p.muted),
            text(tr("Archive passwords (tried in order)")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            pws,
            i18n::row(vec![
                text_input("password", &self.password_input).on_input(Message::PasswordInput).on_submit(Message::PasswordAdd).secure(true).padding([4, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Add")).shaping(i18n::shaping()).size(12)).padding([4, 12]).on_press(Message::PasswordAdd).style(secondary_button(p)).into(),
            ])
            .spacing(6),
            horizontal_rule(1),
            text(tr("Video sites")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            i18n::row(vec![
                text(match crate::services::VideoSiteServiceImpl::yt_dlp() {
                    Some(p) => format!("yt-dlp: {}", p.display()),
                    None => "yt-dlp isn't installed: YouTube, Vimeo, TikTok… pages and playlists need it".into(),
                })
                .size(11.5)
                .color(p.muted)
                .width(Length::Fill)
                .align_x(i18n::align_x())
                .into(),
                button(text(tr("Get yt-dlp")).shaping(i18n::shaping()).size(11)).padding([3, 10]).on_press(Message::GetTool(HelperTool::YtDlp)).style(secondary_button(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            horizontal_rule(1),
            i18n::check(tr("Click'n'Load: accept links from websites' download buttons (127.0.0.1:9666)"), s.click_n_load, Message::ClickNLoad, 14.0, 12.0),
            i18n::check(tr("Keep the computer awake while downloading"), s.prevent_sleep, Message::PreventSleep, 14.0, 12.0),
            i18n::row(vec![
                text(tr("Reconnect")).shaping(i18n::shaping()).size(12).width(Length::Fixed(80.0)).align_x(i18n::align_x()).into(),
                text_input("command that gets a new IP from your router", &s.reconnect_command).on_input(Message::ReconnectCommand).padding([4, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(tr("Changes on this page are saved right away.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(10)
        .align_x(i18n::align_x())
        .into()
    }

    fn dialog_grabber(&self) -> Element<'_, Message> {
        let p = self.palette;
        let g = &self.grabber;
        let depth_names = ["Only this page", "1 level of links", "2 levels", "3 levels"];
        let mut depth_items: Vec<Element<'_, Message>> = vec![
            text(tr("Follow links")).shaping(i18n::shaping()).size(12).width(Length::Fixed(100.0)).align_x(i18n::align_x()).into(),
        ];
        for (i, name) in depth_names.iter().enumerate() {
            depth_items.push(
                button(text(*name).size(11)).padding([3, 8]).on_press(Message::GrabDepth(i as u32)).style(flat_button(p, g.depth == i as u32)).into(),
            );
        }
        let depth_row = i18n::row(depth_items).spacing(6).align_y(Alignment::Center);
        let mut body = column![
            i18n::row(vec![
                text(tr("Start page")).shaping(i18n::shaping()).size(12).width(Length::Fixed(100.0)).align_x(i18n::align_x()).into(),
                text_input("https://example.com/downloads/", &g.url)
                    .on_input(Message::GrabUrl)
                    .on_submit(Message::RunGrab)
                    .padding([6, 8])
                    .size(12)
                    .style(input_style(p))
                    .into(),
                button(text(if g.busy { "Scanning…" } else { "Scan" }).size(12))
                    .padding([6, 14])
                    .on_press_maybe((!g.busy).then_some(Message::RunGrab))
                    .style(primary_button(p))
                    .into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            depth_row,
            i18n::row(vec![
                text(tr("File types")).shaping(i18n::shaping()).size(12).width(Length::Fixed(100.0)).align_x(i18n::align_x()).into(),
                text_input("zip pdf mp4", &g.extensions).on_input(Message::GrabExtensions).padding([5, 8]).size(12).style(input_style(p)).into(),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
            text(tr("Pages on the same site are followed (up to 300 pages). Files may be on other servers.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(10)
        .align_x(i18n::align_x());
        if let Some(e) = &g.error {
            body = body.push(text(e.clone()).size(11.5).color(p.danger));
        }
        let picked = g.found.iter().filter(|f| f.1).count();
        if g.scanned {
            body = body.push(horizontal_rule(1)).push(
                i18n::row(vec![
                    text(format!("{} file(s) found, {} selected", g.found.len(), picked)).size(12).into(),
                    horizontal_space().into(),
                    button(text(tr("Select all")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::GrabAll(true)).style(secondary_button(p)).into(),
                    button(text(tr("Select none")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::GrabAll(false)).style(secondary_button(p)).into(),
                ])
                .spacing(6)
                .align_y(Alignment::Center),
            );
            let mut list = column![].spacing(2).align_x(i18n::align_x());
            for (i, (url, on)) in g.found.iter().enumerate().take(1000) {
                list = list.push(i18n::check(url.clone(), *on, move |b| Message::GrabToggle(i, b), 14.0, 11.5));
            }
            body = body.push(scrollable(list).height(self.fit(300.0)));
        }
        let footer = self.button_row(640.0, vec![
            horizontal_space().into(),
            button(text(format!("Download {} file(s)", picked)).size(12))
                .padding([6, 14])
                .on_press_maybe((picked > 0).then_some(Message::GrabDownload))
                .style(primary_button(p))
                .into(),
            button(text(tr("Save pages offline…")).shaping(crate::ui::i18n::shaping()).size(12)).padding([6, 12]).on_press_maybe((!g.url.trim().is_empty() && !g.busy).then_some(Message::GrabSaveOffline)).style(secondary_button(p)).into(),
            button(text(tr("Save as project (every 24 h)")).shaping(i18n::shaping()).size(12)).padding([6, 12]).on_press_maybe((!g.url.trim().is_empty()).then_some(Message::GrabSaveProject)).style(secondary_button(p)).into(),
            button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ]);
        self.dialog_frame_icon("\u{E774}", "Site grabber".into(), 760.0, body.into(), footer)
    }

    /// The Search tab of the main window: search box, category and plugin pickers, the
    /// plugin list (+ adds one) and the results.
    pub(super) fn search_panel(&self) -> Element<'_, Message> {
        use crate::constants::SearchCategory;
        let p = self.palette;
        let s = &self.tsearch;
        let disabled = self.queue_manager.torrent_settings().disabled_search_plugins;
        let plugins = crate::services::SearchServiceImpl.installed(&disabled);
        let mut choices: Vec<String> = vec!["Only enabled".into(), "All plugins".into()];
        choices.extend(plugins.iter().map(|p| p.name.clone()));
        let choice = if choices.contains(&s.plugin_choice) { s.plugin_choice.clone() } else { "Only enabled".into() };
        let bar = i18n::row(vec![
            text_input("Search torrents", &s.query).on_input(Message::SearchQuery).on_submit(Message::RunSearch).padding([6, 8]).size(12).style(input_style(p)).into(),
            pick_list(&SearchCategory::ALL[..], Some(s.category), Message::SearchCategoryPicked).text_size(12).padding([5, 8]).into(),
            pick_list(choices, Some(choice), Message::SearchPluginPicked).text_size(12).padding([5, 8]).into(),
            button(text(tr(if s.busy { "Searching…" } else { "Search" })).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press_maybe((!s.busy).then_some(Message::RunSearch)).style(primary_button(p)).into(),
            button(text(tr("Search plugins…")).shaping(i18n::shaping()).size(12)).padding([6, 12]).on_press(Message::SearchTogglePlugins).style(secondary_button(p)).into(),
        ])
        .spacing(8)
        .align_y(Alignment::Center);
        let mut body = column![bar].spacing(10).align_x(i18n::align_x());

        for e in &s.errors {
            body = body.push(text(e.clone()).size(11.5).color(p.danger));
        }
        // Filters, like a torrent client's search: name text, minimum seeds, size range.
        let small = |ph: &'static str, v: &str, f: fn(String) -> Message, w: f32| {
            text_input(ph, v).on_input(f).padding([4, 6]).size(11.5).width(Length::Fixed(w)).style(input_style(p))
        };
        body = body.push(
            i18n::row(vec![
                small("Filter search results…", &s.filter, Message::SearchFilter, 220.0).into(),
                text(tr("Seeds ≥")).shaping(i18n::shaping()).size(11.5).color(p.muted).into(),
                small("0", &s.min_seeds, Message::SearchMinSeeds, 50.0).into(),
                text(tr("Size")).shaping(i18n::shaping()).size(11.5).color(p.muted).into(),
                small("min MB", &s.min_mb, Message::SearchMinMb, 70.0).into(),
                text(tr("to")).shaping(i18n::shaping()).size(11.5).color(p.muted).into(),
                small("max MB", &s.max_mb, Message::SearchMaxMb, 70.0).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
        );
        let needle = s.filter.trim().to_lowercase();
        let min_seeds: u32 = s.min_seeds.trim().parse().unwrap_or(0);
        let mb = |v: &str| v.trim().parse::<f64>().ok().map(|m| (m * 1_048_576.0) as u64);
        let (min_size, max_size) = (mb(&s.min_mb), mb(&s.max_mb));
        let shown: Vec<(usize, &crate::services::SearchResult)> = s
            .results
            .iter()
            .enumerate()
            .filter(|(_, r)| needle.is_empty() || r.title.to_lowercase().contains(&needle))
            .filter(|(_, r)| r.seeders >= min_seeds)
            .filter(|(_, r)| min_size.is_none_or(|m| r.size >= m) && max_size.is_none_or(|m| r.size == 0 || r.size <= m))
            .collect();
        let h = |t: &'static str, w: Length| -> Element<'_, Message> {
            text(tr(t)).shaping(i18n::shaping()).size(11).color(p.muted).width(w).align_x(i18n::align_x()).into()
        };
        // No room for a name next to the other columns: it gets a line of its own.
        let side = if self.prefs.show_categories { 181.0 } else { 0.0 };
        // Translated button labels are often longer.
        let actions = if i18n::active() { 250.0 } else { 190.0 };
        let narrow = self.room().width - side < 670.0 + actions;
        let mut rows = column![i18n::row(vec![
            if narrow { horizontal_space().width(Length::Fixed(0.0)).into() } else { h("Name", Length::Fill) },
            h("Size", Length::Fixed(80.0)),
            h("Seeders", Length::Fixed(56.0)),
            h("Leechers", Length::Fixed(56.0)),
            h("Engine", Length::Fixed(100.0)),
            h("Published", Length::Fixed(90.0)),
            h("", Length::Fixed(actions)),
        ])
        .spacing(6)]
        .spacing(3);
        if s.searched && !s.busy {
            rows = rows.push(text(format!("Results (showing {} out of {})", shown.len(), s.results.len())).size(11).color(p.muted));
        }
        let title = |r: &crate::services::SearchResult| -> Element<'_, Message> {
            text(r.title.clone()).size(11.5).wrapping(Wrapping::Glyph).width(Length::Fill).align_x(i18n::align_x()).into()
        };
        for (i, r) in shown.into_iter().take(500) {
            rows = rows.push(
                column![].push_maybe(narrow.then(|| title(r))).push(i18n::row(vec![
                    if narrow { horizontal_space().width(Length::Fixed(0.0)).into() } else { title(r) },
                    text(if r.size == 0 { "–".into() } else { format::bytes(r.size) }).size(11.5).width(Length::Fixed(80.0)).align_x(i18n::align_x()).into(),
                    text(r.seeders.to_string()).size(11.5).width(Length::Fixed(56.0)).align_x(i18n::align_x()).into(),
                    text(r.leechers.to_string()).size(11.5).width(Length::Fixed(56.0)).align_x(i18n::align_x()).into(),
                    text(r.source.clone()).size(11).color(p.muted).width(Length::Fixed(100.0)).align_x(i18n::align_x()).into(),
                    text(r.published.clone()).size(11).color(p.muted).width(Length::Fixed(90.0)).align_x(i18n::align_x()).into(),
                    i18n::row(vec![
                        button(text(tr("Download")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::SearchDownload(i)).style(secondary_button(p)).into(),
                        button(text(tr("Page")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press_maybe(r.page.starts_with("http").then_some(Message::SearchOpenPage(i))).style(secondary_button(p)).into(),
                        button(text(tr("Copy")).shaping(i18n::shaping()).size(11)).padding([2, 8]).on_press(Message::SearchCopyLink(i)).style(secondary_button(p)).into(),
                    ])
                    .spacing(4)
                    .width(Length::Fixed(actions))
                    .into(),
                ])
                .spacing(6)
                .align_y(Alignment::Center)),
            );
        }
        body = body.push(scrollable(beside_scrollbar(rows)).height(Length::Fill));
        let footer = i18n::row(vec![text(tr("Only download what you have the right to.")).shaping(i18n::shaping()).size(10.5).color(p.muted).into(), horizontal_space().into()]).align_y(Alignment::Center);
        container(column![body.height(Length::Fill), horizontal_rule(1), footer].spacing(8)).padding([10, 14]).height(Length::Fill).into()
    }

    /// Search plugins window: the installed plugins as a table (name, version, url,
    /// enabled), settings for plugins that need them, and the actions along the bottom.
    fn dialog_search_plugins(&self) -> Element<'_, Message> {
        let p = self.palette;
        let disabled = self.queue_manager.torrent_settings().disabled_search_plugins;
        let plugins = crate::services::SearchServiceImpl.installed(&disabled);
        let h = |t: &'static str, w: Length| -> Element<'_, Message> {
            text(tr(t)).shaping(i18n::shaping()).size(11).color(p.muted).width(w).align_x(i18n::align_x()).into()
        };
        let mut table = column![i18n::row(vec![
            h("Name", Length::FillPortion(3)),
            h("Version", Length::Fixed(60.0)),
            h("Url", Length::FillPortion(4)),
            h("Enabled", Length::Fixed(60.0)),
            h("", Length::Fixed(80.0)),
        ])
        .spacing(8)]
        .spacing(4);
        if plugins.is_empty() {
            table = table.push(text(tr("No search plugins installed. Click Install a new one.")).shaping(i18n::shaping()).size(12).color(p.muted).align_x(i18n::align_x()));
        }
        for pl in &plugins {
            let (id, id2) = (pl.id.clone(), pl.id.clone());
            table = table.push(
                i18n::row(vec![
                    text(pl.name.clone()).size(12).width(Length::FillPortion(3)).align_x(i18n::align_x()).into(),
                    text(pl.version.clone()).size(12).width(Length::Fixed(60.0)).align_x(i18n::align_x()).into(),
                    text(pl.url.clone()).size(11.5).color(p.muted).wrapping(Wrapping::Glyph).width(Length::FillPortion(4)).align_x(i18n::align_x()).into(),
                    container(checkbox("", pl.enabled).spacing(0).on_toggle(move |b| Message::PluginEnabled(id.clone(), b)).size(14)).width(Length::Fixed(60.0)).into(),
                    button(text(tr("Uninstall")).shaping(i18n::shaping()).size(11)).padding([2, 8]).width(Length::Fixed(80.0)).on_press(Message::PluginRemove(id2)).style(secondary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
            // Values the plugin asks for (e.g. a server address and key).
            for (name, value) in &pl.settings {
                let (pid, pname) = (pl.id.clone(), name.clone());
                let secret = name.contains("key") || name.contains("token") || name.contains("password");
                table = table.push(
                    i18n::row(vec![
                        Space::with_width(Length::Fixed(24.0)).into(),
                        text(name.replace('_', " ")).size(11).color(p.muted).width(Length::Fixed(90.0)).align_x(i18n::align_x()).into(),
                        text_input(name, value)
                            .on_input(move |v| Message::PluginSetting(pid.clone(), pname.clone(), v))
                            .secure(secret)
                            .padding([3, 6])
                            .size(11.5)
                            .width(Length::Fixed(320.0))
                            .style(input_style(p))
                            .into(),
                    ])
                    .spacing(6)
                    .align_y(Alignment::Center),
                );
            }
        }
        let mut body = column![
            text(tr("Installed search plugins:")).shaping(i18n::shaping()).size(12).align_x(i18n::align_x()),
            container(scrollable(beside_scrollbar(table)).height(self.fit(260.0))).padding(8).style(panel(p, p.sidebar)),
            text(tr("Search plugins are small files that tell the app how to search one site; they run inside the app. Only install plugins you trust, and only download what you have the right to.")).shaping(i18n::shaping()).size(10.5).color(p.muted).align_x(i18n::align_x()),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        for e in &self.tsearch.errors {
            body = body.push(text(e.clone()).size(11.5).color(p.danger));
        }
        let footer = i18n::row(vec![
            button(text(tr("Install a new one")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::OpenAddPlugin).style(primary_button(p)).into(),
            button(text(tr("Check for updates")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::PluginsCheckUpdates).style(secondary_button(p)).into(),
            horizontal_space().into(),
            button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ])
        .spacing(8);
        self.dialog_frame_icon("\u{E721}", "Search plugins".into(), 720.0, body.into(), footer.into())
    }

    /// Plugin source window: install from a file on this computer or from a web link.
    /// Every plugin there is, with its state and an Install button.
    fn dialog_plugins(&self) -> Element<'_, Message> {
        let p = self.palette;
        let state = &self.extension;
        let heading = |t: &str| text(tr(t)).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x());
        let line = |name: String, about: String, action: Element<'static, Message>| -> Element<'_, Message> {
            i18n::row(vec![
                column![
                    text(name).shaping(i18n::shaping()).size(12).align_x(i18n::align_x()),
                    text(about).shaping(i18n::shaping()).size(11).color(p.muted).align_x(i18n::align_x()),
                ]
                .align_x(i18n::align_x())
                .width(Length::Fill)
                .into(),
                action,
            ])
            .spacing(8)
            .align_y(Alignment::Center)
            .into()
        };
        let install = |label: &str, msg: Message| -> Element<'static, Message> {
            button(text(tr(label)).shaping(i18n::shaping()).size(11.5)).padding([5, 14]).on_press(msg).style(primary_button(p)).into()
        };
        let label = |t: &str| -> Element<'static, Message> { text(tr(t)).shaping(i18n::shaping()).size(11.5).color(p.muted).into() };
        let small = |t: &str, msg: Message| -> Element<'static, Message> {
            button(text(tr(t)).shaping(i18n::shaping()).size(11.5)).padding([5, 10]).on_press(msg).style(secondary_button(p)).into()
        };
        // An installed plugin can be installed again (a fresh copy, settings kept) or removed.
        let installed = |again: Option<Message>, remove: Option<Message>| -> Element<'static, Message> {
            let mut row = vec![label("Installed")];
            row.extend(again.map(|m| small("Install again", m)));
            row.extend(remove.map(|m| small("Remove", m)));
            i18n::row(row).spacing(6).align_y(Alignment::Center).into()
        };

        let mut browsers = column![heading("Browser extension")].spacing(8).align_x(i18n::align_x());
        for b in Browser::ALL {
            let here = state.found.as_ref().map(|f| f.iter().any(|(x, _)| *x == b));
            let about = match here {
                None => "Looking for it…",
                Some(true) => "On this computer",
                Some(false) => "Not found on this computer; a portable copy works too",
            };
            browsers = browsers.push(line(b.name().to_string(), tr(about), install("Install…", Message::ExtensionFor(b))));
        }
        browsers = browsers.push(line("Safari".into(), tr("Only on a Mac: Apple requires Xcode to turn the extension into an app"), label("Not available here")));

        let have = crate::services::SearchServiceImpl.installed(&[]);
        let mut search = column![heading("Torrent search")].spacing(8).align_x(i18n::align_x());
        for (i, (id, about, _)) in crate::services::READY_PLUGINS.iter().enumerate() {
            let (name, about) = about.split_once(": ").unwrap_or((about, ""));
            let action = match have.iter().find(|p| p.id == *id) {
                Some(p) if crate::services::SearchServiceImpl::needs_setup(p) => install("Set up…", Message::SearchTogglePlugins),
                Some(p) => installed(Some(Message::PluginInstallReady(i)), Some(Message::PluginRemove(p.id.clone()))),
                None => install("Install", Message::PluginInstallReady(i)),
            };
            search = search.push(line(name.to_string(), tr(about), action));
        }
        // Newer than this version of the app: they come from the project's repository.
        let listed = &self.tsearch.listed;
        for (i, c) in listed.iter().enumerate() {
            let (name, about) = c.about.split_once(": ").unwrap_or((&c.about, ""));
            let about = if c.by.is_empty() { about.to_string() } else { format!("{} ({} {})", about, tr("by"), c.by) };
            let action = match have.iter().find(|p| p.id == c.id) {
                Some(p) if crate::services::SearchServiceImpl::needs_setup(p) => install("Set up…", Message::SearchTogglePlugins),
                Some(p) => installed(Some(Message::PluginInstallListed(i)), Some(Message::PluginRemove(p.id.clone()))),
                None => install("Install", Message::PluginInstallListed(i)),
            };
            search = search.push(line(name.to_string(), about, action));
        }
        search = search.push(
            i18n::row(vec![
                button(text(tr("Manage…")).shaping(i18n::shaping()).size(11.5)).padding([5, 12]).on_press(Message::SearchTogglePlugins).style(secondary_button(p)).into(),
            ])
            .spacing(8),
        );

        let mut others = column![
            heading("Plugins from other people"),
            text(tr("Paste the link to a plugin file (.json), or pick one on this computer. It only tells RIDE how to search a site; no program runs. Still, use sites you trust.")).shaping(i18n::shaping()).size(11).color(p.muted).align_x(i18n::align_x()),
            i18n::row(vec![
                text_input("https://example.org/plugins/site.json", &self.tsearch.plugin_url).on_input(Message::PluginUrl).on_submit(Message::PluginInstallUrl).padding([5, 8]).size(12).style(input_style(p)).into(),
                button(text(tr("Install")).shaping(i18n::shaping()).size(11.5)).padding([5, 14]).on_press_maybe((!self.tsearch.plugin_url.trim().is_empty()).then_some(Message::PluginInstallUrl)).style(primary_button(p)).into(),
                small("From a file…", Message::PluginInstallFile),
            ])
            .spacing(8)
            .align_y(Alignment::Center),
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        if let Some(n) = &self.tsearch.plugin_note {
            others = others.push(text(n.clone()).size(11.5).color(if n.starts_with("Not added") { p.danger } else { p.muted }));
        }
        for x in have.iter().filter(|x| !crate::services::READY_PLUGINS.iter().any(|(id, _, _)| x.id == *id) && !listed.iter().any(|c| c.id == x.id)) {
            others = others.push(line(x.name.clone(), x.url.clone(), installed(None, Some(Message::PluginRemove(x.id.clone())))));
        }

        let mut helpers = column![heading("Helper programs")].spacing(8).align_x(i18n::align_x());
        for t in HelperTool::ALL {
            let action = match &state.tools {
                _ if state.getting.contains(&t) => label("Downloading…"),
                None => label("Checking…"),
                Some(have) if have.contains(&t) => installed(Some(Message::GetTool(t)), None),
                Some(_) => install("Install", Message::GetTool(t)),
            };
            helpers = helpers.push(line(t.name().to_string(), tr(t.about()), action));
        }

        let mut body = column![].spacing(14);
        for e in &self.tsearch.errors {
            body = body.push(text(e.clone()).size(11.5).color(p.danger));
        }
        let body = body.push(browsers).push(horizontal_rule(1)).push(search).push(horizontal_rule(1)).push(others).push(horizontal_rule(1)).push(helpers);
        let body = scrollable(beside_scrollbar(body)).height(self.fit(400.0));
        let footer = i18n::row(vec![
            button(text(tr("Install all")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::InstallAllPlugins).style(primary_button(p)).into(),
            text(tr("Search plugins and helper programs. Browsers need a click each.")).shaping(i18n::shaping()).size(11).color(p.muted).into(),
            horizontal_space().into(),
            button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ])
        .spacing(10)
        .align_y(Alignment::Center);
        self.dialog_frame_icon("\u{E71D}", "Plugins".into(), 600.0, body.into(), footer.into())
    }

    /// Browsers don't let programs add an extension, so this does what it can (saves the
    /// files, opens the browser, copies the address) and shows the few steps left.
    fn dialog_browser_extension(&self) -> Element<'_, Message> {
        let p = self.palette;
        let state = &self.extension;
        let line = |t: String| text(t).shaping(i18n::shaping()).size(12).align_x(i18n::align_x());
        let small = |label: &'static str, msg: Message| -> Element<'_, Message> {
            button(text(tr(label)).shaping(i18n::shaping()).size(11.5)).padding([4, 10]).on_press(msg).style(secondary_button(p)).into()
        };
        let mut body = column![line(tr("The extension sends downloads, videos and magnet links from your browser to RIDE. Pick your browser:"))]
            .spacing(12)
            .align_x(i18n::align_x());

        match &state.found {
            None => body = body.push(line(tr("Looking for browsers…")).color(p.muted)),
            Some(found) => {
                // Nothing recognised (a portable browser, for example): offer them all.
                let browsers: Vec<Browser> = if found.is_empty() { Browser::ALL.to_vec() } else { found.iter().map(|(b, _)| *b).collect() };
                let picked = state.chosen.as_ref().map(|(b, _)| *b);
                body = body.push(
                    i18n::row(
                        browsers
                            .into_iter()
                            .map(|b| {
                                let b_text = button(text(b.name()).size(12)).padding([7, 12]).on_press(Message::ExtensionFor(b));
                                if picked == Some(b) { b_text.style(primary_button(p)).into() } else { b_text.style(secondary_button(p)).into() }
                            })
                            .collect(),
                    )
                    .spacing(8),
                );
            }
        }

        if let Some((browser, folder)) = &state.chosen {
            let page = browser.extensions_page();
            let path = folder.display().to_string();
            let copyable = |value: String, buttons: Vec<Element<'static, Message>>| {
                let mut items: Vec<Element<'_, Message>> = vec![text(value).size(11.5).wrapping(Wrapping::Glyph).width(Length::Fill).into()];
                items.extend(buttons);
                container(i18n::row(items).spacing(8).align_y(Alignment::Center)).padding([6, 10]).style(panel(p, p.sidebar))
            };
            let copy = |value: &str| -> Element<'static, Message> {
                button(text(tr("Copy")).shaping(i18n::shaping()).size(11.5)).padding([4, 10]).on_press(Message::CopyText(value.to_string())).style(secondary_button(p)).into()
            };
            body = body.push(horizontal_rule(1));
            body = body
                .push(line(tr("1. In the browser, click the address bar, paste this address (it's already copied) and press Enter:")))
                .push(copyable(page.to_string(), vec![copy(page)]));
            if *browser == Browser::Firefox {
                let manifest = folder.join("manifest.json").display().to_string();
                body = body
                    .push(line(tr("2. Click “Load Temporary Add-on…”, paste this file name and press Enter:")))
                    .push(copyable(manifest.clone(), vec![copy(&manifest)]))
                    .push(line(tr("Firefox removes it when it closes, because it only keeps add-ons signed by Mozilla. Repeat these steps next time.")).color(p.muted));
            } else {
                body = body
                    .push(line(tr("2. Turn on “Developer mode” on that page.")))
                    .push(line(tr("3. Click “Load unpacked”, paste this folder and press Enter, then “Select Folder”:")))
                    .push(copyable(path.clone(), vec![copy(&path)]))
                    .push(line(tr("Done: the RIDE icon is in the browser's extensions menu. Keep the folder; the browser uses it, and RIDE updates it.")).color(p.muted));
            }
            body = body.push(small("Open the folder", Message::ShowFolder(folder.clone())));
        }
        if let Some(e) = &state.error {
            body = body.push(text(e.clone()).size(11.5).color(p.danger));
        }
        let footer = i18n::row(vec![
            horizontal_space().into(),
            button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ]);
        self.dialog_frame_icon("\u{E774}", "Add to your browser".into(), 620.0, body.into(), footer.into())
    }

    fn dialog_add_search_plugin(&self) -> Element<'_, Message> {
        let p = self.palette;
        let s = &self.tsearch;
        let mut ready = column![].spacing(6);
        for (i, (_, about, _)) in crate::services::READY_PLUGINS.iter().enumerate() {
            ready = ready.push(
                i18n::row(vec![
                    text(tr(about)).shaping(i18n::shaping()).size(12).width(Length::Fill).align_x(i18n::align_x()).into(),
                    button(text(tr("Install")).shaping(i18n::shaping()).size(12)).padding([5, 14]).on_press(Message::PluginInstallReady(i)).style(primary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        let mut body = column![
            text(tr("Ready to use:")).shaping(i18n::shaping()).size(12).align_x(i18n::align_x()),
            ready,
            text(tr("Search plugin source:")).shaping(i18n::shaping()).size(12).align_x(i18n::align_x()),
            i18n::row(vec![
                button(text(tr("Local file")).shaping(i18n::shaping()).size(12)).padding([8, 22]).on_press(Message::PluginInstallFile).style(secondary_button(p)).into(),
                button(text(tr("Web link")).shaping(i18n::shaping()).size(12)).padding([8, 22]).on_press(Message::PluginShowLink).style(secondary_button(p)).into(),
            ])
            .spacing(10),
        ]
        .spacing(10)
        .align_x(i18n::align_x());
        if s.show_link_input {
            body = body.push(text(tr("Plugin URL:")).shaping(i18n::shaping()).size(12).align_x(i18n::align_x())).push(
                i18n::row(vec![
                    text_input("https://example.org/plugins/site.json", &s.plugin_url).on_input(Message::PluginUrl).on_submit(Message::PluginInstallUrl).padding([6, 8]).size(12).style(input_style(p)).into(),
                    button(text(tr("OK")).shaping(i18n::shaping()).size(12)).padding([6, 16]).on_press(Message::PluginInstallUrl).style(primary_button(p)).into(),
                ])
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        if let Some(n) = &s.plugin_note {
            body = body.push(text(n.clone()).size(11.5).color(if n.starts_with("Not added") { p.danger } else { p.muted }));
        }
        let footer = i18n::row(vec![horizontal_space().into(), button(text(tr("Cancel")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::SearchTogglePlugins).style(secondary_button(p)).into()]);
        self.dialog_frame_icon("\u{E710}", "Plugin source".into(), 460.0, body.into(), footer.into())
    }

    fn dialog_edit_tags(&self, ids: &[crate::model::DownloadId]) -> Element<'_, Message> {
        let p = self.palette;
        let mut chip_items: Vec<Element<'_, Message>> = Vec::new();
        for (name, _) in self.queue_manager.tag_counts().into_iter().take(8) {
            let mut next = crate::model::TagItem::parse(&self.tags_input);
            let on = next.iter().any(|t| t.eq_ignore_ascii_case(&name));
            if on {
                next.retain(|t| !t.eq_ignore_ascii_case(&name));
            } else {
                next.push(name.clone());
            }
            chip_items.push(
                button(text(name).size(11))
                    .padding([2, 8])
                    .on_press(Message::TagsInput(next.join(", ")))
                    .style(flat_button(p, on))
                    .into(),
            );
        }
        let known = i18n::row(chip_items).spacing(6);
        let body = column![
            text(format!("Tags for {} item(s), separated by commas. Leave empty to remove all tags.", ids.len())).size(12).color(p.muted),
            text_input("e.g. work, linux, movies", &self.tags_input)
                .on_input(Message::TagsInput)
                .on_submit(Message::SaveTags)
                .padding([6, 8])
                .size(12)
                .style(input_style(p)),
            known,
        ]
        .spacing(10)
        .align_x(i18n::align_x());
        let footer = i18n::row(vec![
            horizontal_space().into(),
            button(text(tr("Save")).shaping(i18n::shaping()).size(12)).padding([6, 16]).on_press(Message::SaveTags).style(primary_button(p)).into(),
            button(text(tr("Cancel")).shaping(i18n::shaping()).size(12)).padding([6, 14]).on_press(Message::CloseDialog).style(secondary_button(p)).into(),
        ])
        .spacing(8);
        self.dialog_frame_icon("\u{E8EC}", "Tags".into(), 420.0, body.into(), footer.into())
    }

    fn dialog_statistics(&self) -> Element<'_, Message> {
        use crate::services::{StatsServiceImpl, StatsServiceTrait};
        let p = self.palette;
        let st = StatsServiceImpl::global();
        let (mut t_down, mut t_up, mut t_count) = (0u64, 0u64, 0usize);
        for d in self.downloads.iter().filter(|d| d.is_torrent) {
            if let Some(x) = self.queue_manager.torrent_details(d.id) {
                t_down += x.extra.all_time_download;
                t_up += x.extra.all_time_upload;
                t_count += 1;
            }
        }
        let count = |s: crate::constants::DownloadStatus| self.downloads.iter().filter(|d| d.status == s).count();
        let kv = |k: &'static str, v: String| {
            i18n::row(vec![text(tr(k)).shaping(i18n::shaping()).size(12).color(p.muted).width(Length::Fixed(220.0)).align_x(i18n::align_x()).into(), text(v).size(12).align_x(i18n::align_x()).into()]).spacing(8)
        };
        let body = column![
            text(tr("This session")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            kv("Downloaded (web)", format::bytes(st.session_bytes())),
            kv("Downloads finished", st.session_completed().to_string()),
            horizontal_rule(1),
            text(tr("All time")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            kv("Downloaded (web)", format::bytes(st.all_time_bytes())),
            kv("Downloads finished", st.all_time_completed().to_string()),
            horizontal_rule(1),
            text(format!("Torrents in the list ({})", t_count)).size(12.5).align_x(i18n::align_x()),
            kv("Downloaded", format::bytes(t_down)),
            kv("Uploaded", format::bytes(t_up)),
            kv("Share ratio", if t_down == 0 { "–".into() } else { format!("{:.2}", t_up as f64 / t_down as f64) }),
            horizontal_rule(1),
            text(tr("The list now")).shaping(i18n::shaping()).size(12.5).align_x(i18n::align_x()),
            kv("Downloading / waiting", format!("{} / {}", count(crate::constants::DownloadStatus::Downloading), count(crate::constants::DownloadStatus::Queued))),
            kv("Paused / failed", format!("{} / {}", count(crate::constants::DownloadStatus::Paused), count(crate::constants::DownloadStatus::Error))),
            kv("Finished", count(crate::constants::DownloadStatus::Completed).to_string()),
        ]
        .spacing(5)
        .align_x(i18n::align_x());
        let footer = i18n::row(vec![horizontal_space().into(), button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 16]).on_press(Message::CloseDialog).style(secondary_button(p)).into()]);
        self.dialog_frame_icon("\u{E9D2}", "Statistics".into(), 460.0, body.into(), footer.into())
    }

    fn dialog_about(&self) -> Element<'_, Message> {
        let p = self.palette;
        let keys = [
            ("Ctrl+N", "Add a download"),
            ("Ctrl+B", "Add a batch of links"),
            ("Ctrl+F", "Search"),
            ("Ctrl+A", "Select every visible row"),
            ("Ctrl / Shift + click", "Select several rows"),
            ("Double-click, Enter", "Properties"),
            ("Ctrl+R / Ctrl+P", "Resume / pause selected"),
            ("Del", "Remove selected"),
            ("Ctrl+O", "Options"),
            ("Esc", "Close a menu or dialog"),
        ];
        let mut table = column![].spacing(3).align_x(i18n::align_x());
        for (k, v) in keys {
            table = table.push(i18n::row(vec![text(k).size(11.5).width(Length::Fixed(170.0)).align_x(i18n::align_x()).into(), text(tr(v)).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()).into()]));
        }
        let body = column![
            text(tr("RIDE")).shaping(i18n::shaping()).size(15).align_x(i18n::align_x()),
            text(format!("Version {}", APP_VERSION)).size(11.5).color(p.muted).align_x(i18n::align_x()),
            text(tr("Segmented HTTP(S) and BitTorrent download manager.")).shaping(i18n::shaping()).size(11.5).align_x(i18n::align_x()),
            horizontal_rule(1),
            text(tr("Keyboard shortcuts")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x()),
            table,
        ]
        .spacing(8)
        .align_x(i18n::align_x());
        self.dialog_frame(
            "About".into(),
            460.0,
            body.into(),
            i18n::row(vec![horizontal_space().into(), button(text(tr("Close")).shaping(i18n::shaping()).size(12)).padding([6, 18]).on_press(Message::CloseDialog).style(primary_button(p)).into()]).into(),
        )
    }
}
