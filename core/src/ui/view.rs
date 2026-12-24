//! Main window layout: menu bar, toolbar, category tree, download list, details and status bar.

use crate::model::DownloadStatus;
use crate::ui::i18n::{self, tr};
use crate::services::DownloadSnapshot;
use crate::ui::app::{list_header_id, needs_yt_dlp, MainTab, search_input_id, DetailsTab, Dialog, Filter, IcedApp, MenuKind, Message};
use crate::ui::format::{self, CategoryGlyph, FileCategory};
use crate::ui::prefs::Column;
use crate::ui::theme::Palette;
use iced::widget::{
    button, column, container, horizontal_rule, horizontal_space, mouse_area, opaque, progress_bar, row, scrollable,
    stack, text, text_input, tooltip, vertical_rule, Space,
};
use iced::widget::text::Wrapping;
use iced::{border, Alignment, Background, Border, Color, Element, Font, Length, Padding, Theme};

/// Windows' built-in icon font (Windows 10 and later).
pub(super) const ICON_FONT: Font = Font::with_name("Segoe MDL2 Assets");

pub(super) fn icon<'a>(glyph: &'a str, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(glyph).font(ICON_FONT).size(size).color(color)
}

/// Width of a menu-bar title: its text plus even padding.
pub(super) fn menu_title_width(label: &str) -> f32 {
    label.chars().count() as f32 * 7.0 + 22.0
}
const MENU_BAR_HEIGHT: f32 = 22.0;
/// Height of the toolbar row (button column + padding), for popups placed under it.
const TOOLBAR_HEIGHT: f32 = 54.0;
const TORRENT_DROPDOWN_W: f32 = 16.0;
const SIDEBAR_WIDTH: f32 = 180.0;
const MENU_WIDTH: f32 = 250.0;
/// List row height (Options › Advanced › Row height; 18–40).
static ROW_HEIGHT_PX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(22);

pub(super) fn set_row_height(px: u32) {
    ROW_HEIGHT_PX.store(px.clamp(18, 40), std::sync::atomic::Ordering::Relaxed);
}

fn row_height() -> f32 {
    ROW_HEIGHT_PX.load(std::sync::atomic::Ordering::Relaxed) as f32
}

// ---- shared style helpers ---------------------------------------------------------------

pub(super) fn flat_button(p: Palette, active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let bg = match (active, status) {
            (true, _) => Some(Background::Color(p.selection)),
            (false, button::Status::Hovered) => Some(Background::Color(p.hover)),
            (false, button::Status::Pressed) => Some(Background::Color(p.selection)),
            _ => None,
        };
        button::Style {
            background: bg,
            text_color: if status == button::Status::Disabled { p.muted } else { p.text },
            border: Border {
                color: if active { p.selection_border } else { Color::TRANSPARENT },
                width: if active { 1.0 } else { 0.0 },
                radius: 3.0.into(),
            },
            ..Default::default()
        }
    }
}

pub(super) fn primary_button(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| {
        let mut bg = p.strong;
        if status == button::Status::Hovered {
            bg = Color { a: 0.88, ..bg };
        }
        button::Style {
            background: Some(Background::Color(if status == button::Status::Disabled { p.track } else { bg })),
            text_color: if status == button::Status::Disabled { p.muted } else { p.background },
            border: border::rounded(3),
            ..Default::default()
        }
    }
}

pub(super) fn secondary_button(p: Palette) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_t, status| button::Style {
        background: Some(Background::Color(if status == button::Status::Hovered { p.hover } else { p.panel })),
        text_color: if status == button::Status::Disabled { p.muted } else { p.text },
        border: Border { color: p.border, width: 1.0, radius: 3.0.into() },
        ..Default::default()
    }
}

pub(super) fn panel(p: Palette, bg: Color) -> impl Fn(&Theme) -> container::Style {
    move |_t| container::Style {
        background: Some(Background::Color(bg)),
        text_color: Some(p.text),
        ..Default::default()
    }
}

pub(super) fn input_style(p: Palette) -> impl Fn(&Theme, text_input::Status) -> text_input::Style {
    move |_t, status| text_input::Style {
        background: Background::Color(p.background),
        border: Border {
            color: if matches!(status, text_input::Status::Focused) { p.selection_border } else { p.border },
            width: 1.0,
            radius: 3.0.into(),
        },
        icon: p.muted,
        placeholder: p.muted,
        value: p.text,
        selection: p.selection,
    }
}

fn status_color(p: Palette, s: DownloadStatus) -> Color {
    match s {
        DownloadStatus::Downloading => p.accent,
        DownloadStatus::Completed => p.muted,
        DownloadStatus::Paused => p.warning,
        DownloadStatus::Error => p.danger,
        DownloadStatus::Queued => p.muted,
    }
}

fn is_video(d: &DownloadSnapshot) -> bool {
    !d.is_torrent && crate::services::VideoSiteServiceTrait::is_video_page(&crate::services::VideoSiteServiceImpl, &d.url)
}

pub(super) fn status_label(d: &DownloadSnapshot) -> String {
    match d.status {
        DownloadStatus::Downloading if d.total_bytes == 0 && d.is_torrent => "Fetching metadata…".into(),
        DownloadStatus::Downloading if is_video(d) && d.downloaded_bytes == 0 => crate::services::fetching_helper().unwrap_or("Reading the video page…").into(),
        // Every part is here; FFmpeg puts picture and sound together.
        DownloadStatus::Downloading if d.total_bytes > 0 && d.downloaded_bytes >= d.total_bytes && is_video(d) => "Joining picture and sound…".into(),
        DownloadStatus::Downloading if d.total_bytes == 0 => "Connecting…".into(),
        DownloadStatus::Completed if d.is_torrent => "Complete (seeding)".into(),
        DownloadStatus::Downloading => "Downloading".into(),
        DownloadStatus::Completed => "Complete".into(),
        DownloadStatus::Paused => "Paused".into(),
        DownloadStatus::Error => "Error".into(),
        DownloadStatus::Queued => "Queued".into(),
    }
}

fn cell<'a>(s: impl text::IntoFragment<'a>, width: Length, color: Color) -> Element<'a, Message> {
    container(text(s).size(11.5).color(color).wrapping(Wrapping::Glyph).shaping(i18n::shaping()).align_x(i18n::align_x()))
        .width(width)
        .height(Length::Fixed(row_height()))
        .align_x(i18n::align_x())
        .clip(true)
        .padding(i18n::pad(4.0, 6.0, 0.0, 6.0))
        .into()
}

/// Black or white, whichever is easier to read on `bg`.
fn readable_on(bg: Color) -> Color {
    let light = 0.299 * bg.r + 0.587 * bg.g + 0.114 * bg.b;
    if light > 0.55 { Color::BLACK } else { Color::WHITE }
}

fn percent_bar<'a>(p: Palette, pct: f32, color: Color, height: f32) -> Element<'a, Message> {
    stack![
        progress_bar(0.0..=100.0, pct.clamp(0.0, 100.0))
            .height(Length::Fixed(height))
            .style(move |_t| progress_bar::Style {
                background: Background::Color(p.track),
                bar: Background::Color(color),
                border: Border { color: p.border, width: 1.0, radius: 2.0.into() },
            }),
        container(text(format!("{:.1}%", pct)).size(10).color(if pct >= 54.0 { readable_on(color) } else { p.text }))
            .center_x(Length::Fill)
            .center_y(Length::Fixed(height)),
    ]
    .into()
}

/// Large progress bar for the download window: percent plus the per-connection map.
pub(super) fn big_progress<'a>(p: Palette, d: &'a DownloadSnapshot) -> Element<'a, Message> {
    column![percent_bar(p, d.progress_percent, status_color(p, d.status), 22.0)].into()
}

// ---- main view --------------------------------------------------------------------------

impl IcedApp {
    pub fn view(&self) -> Element<'_, Message> {
        let p = self.palette;
        let rtl = i18n::is_rtl();
        let mut body = row![];
        if !rtl && self.sidebar_shown() {
            body = body.push(self.view_sidebar()).push(vertical_rule(1));
        }
        let mut main_col = column![self.view_main_tabs()].height(Length::Fill);
        match self.main_tab {
            MainTab::Downloads => {
                main_col = main_col.push(self.view_list());
                if self.prefs.show_details {
                    main_col = main_col.push(horizontal_rule(1)).push(self.view_details());
                }
            }
            MainTab::LinkGrabber => main_col = main_col.push(self.link_grabber_panel()),
            MainTab::Search => main_col = main_col.push(self.search_panel()),
        }
        body = body.push(main_col);
        if rtl && self.sidebar_shown() {
            body = body.push(vertical_rule(1)).push(self.view_sidebar());
        }

        let base: Element<'_, Message> = container(
            column![
                self.view_menu_bar(),
                self.view_toolbar(),
                horizontal_rule(1),
                container(body).height(Length::Fill),
                horizontal_rule(1),
                self.view_status_bar(),
            ]
            .width(Length::Fill)
            .height(Length::Fill),
        )
        .style(panel(p, p.background))
        .into();

        let mut layers = stack![base].width(Length::Fill).height(Length::Fill);

        if let Some(kind) = self.menu {
            let offset: f32 = 6.0
                + MenuKind::ALL
                    .iter()
                    .take_while(|k| **k != kind)
                    .map(|k| menu_title_width(&tr(k.label())))
                    .sum::<f32>();
            layers = layers.push(self.click_away());
            let popup = container(opaque(self.view_menu_popup(self.localize_menu(self.menu_entries(kind)))));
            layers = layers.push(if rtl {
                popup
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Right)
                    .padding(Padding { top: MENU_BAR_HEIGHT, right: offset, bottom: 4.0, ..Padding::ZERO })
            } else {
                popup.padding(Padding { top: MENU_BAR_HEIGHT, left: offset, bottom: 4.0, ..Padding::ZERO })
            });
        } else if self.torrent_dropdown {
            // Under the Torrent toolbar button: toolbar padding + two buttons.
            let offset = 8.0 + 2.0 * (68.0 + 2.0);
            layers = layers.push(self.click_away());
            let popup = container(opaque(self.view_menu_popup(vec![
                MenuEntry::Item { label: tr("Open .torrent file…"), shortcut: String::new(), msg: Some(Message::AddTorrentFile), checked: None },
                MenuEntry::Item { label: tr("Add magnet link…"), shortcut: String::new(), msg: Some(Message::OpenAddMagnet), checked: None },
                MenuEntry::Separator,
                MenuEntry::Item { label: tr("Create torrent…"), shortcut: String::new(), msg: Some(Message::OpenCreateTorrent), checked: None },
            ])));
            layers = layers.push(if rtl {
                popup
                    .width(Length::Fill)
                    .align_x(iced::alignment::Horizontal::Right)
                    .padding(Padding { top: MENU_BAR_HEIGHT + TOOLBAR_HEIGHT, right: offset, ..Padding::ZERO })
            } else {
                popup.padding(Padding { top: MENU_BAR_HEIGHT + TOOLBAR_HEIGHT, left: offset, ..Padding::ZERO })
            });
        } else if let Some(pos) = self.context_menu {
            let entries = self.localize_menu(self.menu_entries(MenuKind::File));
            // Keep the whole menu inside the window: move it up or sideways when needed.
            let room = self.room();
            let left = (if rtl { pos.x - MENU_WIDTH } else { pos.x }).min(room.width - MENU_WIDTH - 14.0).max(4.0);
            let pos = iced::Point::new(left, pos.y.min(room.height - menu_height(&entries) - 6.0).max(4.0));
            layers = layers.push(self.click_away());
            layers = layers.push(
                container(opaque(self.view_menu_popup(entries)))
                    .padding(Padding { top: pos.y, left: pos.x, bottom: 4.0, ..Padding::ZERO }),
            );
        }

        if let Some(dialog) = &self.dialog {
            layers = layers.push(self.view_dialog_layer(dialog));
        }

        mouse_area(layers).on_move(Message::CursorMoved).into()
    }

    /// The categories give way when the window (or a high zoom) leaves too little room.
    fn sidebar_shown(&self) -> bool {
        self.prefs.show_categories && self.room().width >= 640.0
    }

    /// The toolbar's search box, which moves next to the tabs when the toolbar is full.
    fn search_box(&self, width: Length) -> Element<'_, Message> {
        text_input("Search name or URL  (Ctrl+F)", &self.search)
            .id(search_input_id())
            .on_input(Message::SearchChanged)
            .width(width)
            .padding([4, 8])
            .size(12)
            .style(input_style(self.palette))
            .into()
    }

    /// Translated labels are often longer, so the toolbar fills up sooner.
    fn search_in_toolbar(&self) -> bool {
        self.room().width >= if i18n::active() { 1100.0 } else { 960.0 }
    }

    fn click_away(&self) -> Element<'_, Message> {
        mouse_area(Space::new(Length::Fill, Length::Fill))
            .on_press(Message::CloseMenus)
            .on_right_press(Message::CloseMenus)
            .into()
    }

    fn view_menu_bar(&self) -> Element<'_, Message> {
        let p = self.palette;
        let mut items: Vec<Element<'_, Message>> = MenuKind::ALL
            .iter()
            .map(|&kind| {
                button(container(text(tr(kind.label())).shaping(i18n::shaping()).size(12)).center_x(Length::Fill))
                    .width(Length::Fixed(menu_title_width(&tr(kind.label()))))
                    .padding([2, 0])
                    .on_press(Message::OpenMenu(kind))
                    .style(flat_button(p, self.menu == Some(kind)))
                    .into()
            })
            .collect();
        items.push(horizontal_space().into());
        let bar = i18n::row(items).spacing(0).padding([0, 6]).align_y(Alignment::Center);
        container(bar)
            .height(Length::Fixed(MENU_BAR_HEIGHT))
            .width(Length::Fill)
            .center_y(Length::Fixed(MENU_BAR_HEIGHT))
            .style(panel(p, p.panel))
            .into()
    }

    fn view_toolbar(&self) -> Element<'_, Message> {
        let p = self.palette;
        let sel = self.selected_snaps();
        let can_resume = sel
            .iter()
            .any(|d| matches!(d.status, DownloadStatus::Paused | DownloadStatus::Error | DownloadStatus::Queued));
        let can_pause = sel.iter().any(|d| d.status == DownloadStatus::Downloading);
        let any_sel = !sel.is_empty();
        let any_done = self.downloads.iter().any(|d| d.status == DownloadStatus::Completed);

        let mut width = 68.0;
        let mut labels = true;
        let room = self.room().width;
        if room < if i18n::active() { 960.0 } else { 790.0 } {
            // Dropdown arrow, separators, gaps and padding take about 105.
            width = ((room - 105.0) / 10.0).clamp(30.0, 68.0);
            labels = !i18n::active() && width >= 62.0;
        }
        let fixed = !labels || !i18n::active();

        let overlay_open = self.dialog.is_some() || self.menu.is_some() || self.context_menu.is_some();
        let tool = |glyph: &'static str, label: &'static str, tip: &'static str, msg: Option<Message>, _color: Color| {
            let b = button(
                column![icon(glyph, 18.0, if msg.is_some() { p.text } else { p.muted })]
                    .push_maybe(labels.then(|| text(tr(label).replace(' ', " ")).size(10.5).wrapping(Wrapping::None).shaping(i18n::shaping())))
                    .width(if fixed { Length::Fill } else { Length::Shrink })
                .align_x(Alignment::Center)
                .spacing(1),
            )
            // Translated labels are often longer: let the button fit its label.
            .width(if fixed { Length::Fixed(width) } else { Length::Shrink })
            .padding(if fixed { [4, 2] } else { [4, 6] })
            .on_press_maybe(msg)
            .style(flat_button(p, false));
            // Tooltips draw above everything, so hide them while a dialog or menu is open.
            if overlay_open {
                return Element::from(b);
            }
            tooltip(b, container(text(tip).size(10.5)).padding(6).style(move |_t| container::Style {
                background: Some(Background::Color(p.panel)),
                text_color: Some(p.text),
                border: Border { color: p.border, width: 1.0, radius: 3.0.into() },
                ..Default::default()
            }), tooltip::Position::Bottom)
            .into()
        };
        let sep = || -> Element<'_, Message> {
            container(vertical_rule(1)).height(Length::Fixed(30.0)).padding([0, 6]).into()
        };

        let mut items = vec![
            tool("\u{E710}", "Add URL", "Add a new download (Ctrl+N)", Some(Message::OpenAddDialog), p.accent),
            tool("\u{E8FD}", "Batch", "Add many links at once (Ctrl+B)", Some(Message::OpenBatchDialog), p.accent),
            tool(
                "\u{E8AB}",
                "Torrent",
                if crate::services::TorrentServiceImpl::available() {
                    "Open a .torrent file"
                } else {
                    "Torrent support (libtorrent) isn't included in this build"
                },
                Some(Message::AddTorrentFile),
                p.accent,
            ),
            // ▾: more torrent actions (magnet link, create a torrent).
            button(container(icon("\u{E70D}", 9.0, p.text)).center_y(Length::Fixed(38.0)))
                .width(Length::Fixed(TORRENT_DROPDOWN_W))
                .padding([4, 1])
                .on_press(Message::ToggleTorrentDropdown)
                .style(flat_button(p, self.torrent_dropdown))
                .into(),
            sep(),
            tool("\u{E768}", "Resume", "Start or resume the selected downloads (Ctrl+R)", can_resume.then_some(Message::ResumeSelected), p.success),
            tool("\u{E769}", "Pause", "Pause the selected downloads (Ctrl+P)", can_pause.then_some(Message::PauseSelected), p.warning),
            tool("\u{E896}", "Resume All", "Resume every unfinished download", Some(Message::ResumeAll), p.success),
            tool("\u{E71A}", "Pause All", "Pause every running download", Some(Message::PauseAll), p.warning),
            sep(),
            tool("\u{E74D}", "Delete", "Remove the selected downloads (Del)", any_sel.then_some(Message::RequestDeleteSelected), p.danger),
            tool("\u{E73E}", "Clear Done", "Remove all completed downloads from the list", any_done.then_some(Message::RequestDeleteCompleted), p.success),
            sep(),
            tool("\u{E713}", "Options", "Folders, connections and appearance (Ctrl+O)", Some(Message::OpenOptions), p.text),
            horizontal_space().into(),
        ];
        if self.search_in_toolbar() {
            items.push(self.search_box(Length::Fixed(220.0)));
        }
        let bar = i18n::row(items)
        .spacing(2)
        .padding([4, 8])
        .align_y(Alignment::Center);

        container(bar).width(Length::Fill).style(panel(p, p.toolbar)).into()
    }

    fn view_sidebar(&self) -> Element<'_, Message> {
        let p = self.palette;
        let rtl = i18n::is_rtl();
        let item = |indent: u16, glyph: &'static str, label: String, f: Filter| {
            let n = self.count(f);
            let active = self.filter == f;
            button(
                i18n::row(vec![
                    Space::with_width(Length::Fixed(indent as f32)).into(),
                    icon(glyph, 12.0, if active { p.text } else { p.muted }).width(Length::Fixed(20.0)).into(),
                    text(tr(&label)).size(12).wrapping(Wrapping::None).shaping(i18n::shaping()).into(),
                    horizontal_space().into(),
                    text(if n > 0 { n.to_string() } else { String::new() }).size(10.5).color(p.muted).into(),
                ])
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([2, 8])
            .on_press(Message::SelectFilter(f))
            .style(flat_button(p, active))
        };
        let heading = |s: &'static str| {
            container(text(tr(s)).size(10.5).color(p.muted).shaping(i18n::shaping()).align_x(i18n::align_x()))
                .width(Length::Fill)
                .align_x(i18n::align_x())
                .padding(i18n::pad(10.0, 10.0, 2.0, 0.0))
        };

        let collapsed_chevron = if rtl { "\u{E76B}" } else { "\u{E76C}" };
        let mut tree = column![
            i18n::row(vec![
                button(icon(if self.all_expanded { "\u{E70D}" } else { collapsed_chevron }, 10.0, p.muted))
                    .padding([3, 4])
                    .on_press(Message::ToggleAllExpanded)
                    .style(flat_button(p, false))
                    .into(),
                item(0, "\u{E896}", "All Downloads".into(), Filter::All).into(),
            ])
            .align_y(Alignment::Center),
        ]
        .spacing(1);
        if self.all_expanded {
            for c in FileCategory::ALL {
                tree = tree.push(item(22, c.glyph(), c.label().into(), Filter::Category(c)));
            }
            tree = tree
                .push(item(22, "\u{E8AB}", "Torrents".into(), Filter::Torrents))
                .push(item(40, "\u{E898}", "Seeding".into(), Filter::Seeding));
        }
        tree = tree
            .push(item(0, "\u{E823}", "Unfinished".into(), Filter::Unfinished))
            .push(item(0, "\u{E930}", "Finished".into(), Filter::Finished))
            .push(heading("STATUS"))
            .push(item(0, "\u{E74B}", "Downloading".into(), Filter::Downloading))
            .push(item(0, "\u{E916}", "Queued".into(), Filter::Queued))
            .push(item(0, "\u{E769}", "Paused".into(), Filter::Paused))
            .push(item(0, "\u{E783}", "Failed".into(), Filter::Failed))
;
        let cats = self.queue_manager.torrent_settings().categories;
        if !cats.is_empty() {
            tree = tree.push(heading("CATEGORIES"));
            for c in cats {
                let active = self.category_filter.as_deref() == Some(c.name.as_str());
                let n = self.downloads.iter().filter(|d| self.queue_manager.category_of(d.id).as_deref() == Some(c.name.as_str())).count();
                tree = tree.push(
                    button(
                        i18n::row(vec![
                            icon("\u{E8B7}", 12.0, if active { p.text } else { p.muted }).width(Length::Fixed(20.0)).into(),
                            text(c.name.clone()).size(12).wrapping(Wrapping::None).shaping(i18n::shaping()).into(),
                            horizontal_space().into(),
                            text(if n > 0 { n.to_string() } else { String::new() }).size(10.5).color(p.muted).into(),
                        ])
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([2, 8])
                    .on_press(Message::SelectCategory(c.name.clone()))
                    .style(flat_button(p, active)),
                );
            }
        }
        let tag_list = self.queue_manager.tag_counts();
        if !tag_list.is_empty() {
            tree = tree.push(heading("TAGS"));
            for (name, n) in tag_list {
                let active = self.tag_filter.as_deref() == Some(name.as_str());
                tree = tree.push(
                    button(
                        i18n::row(vec![
                            icon("\u{E8EC}", 12.0, if active { p.text } else { p.muted }).width(Length::Fixed(20.0)).into(),
                            text(name.clone()).size(12).wrapping(Wrapping::None).shaping(i18n::shaping()).into(),
                            horizontal_space().into(),
                            text(n.to_string()).size(10.5).color(p.muted).into(),
                        ])
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([2, 8])
                    .on_press(Message::SelectTag(name))
                    .style(flat_button(p, active)),
                );
            }
        }

        container(scrollable(tree.padding([6, 4])).height(Length::Fill))
            .width(Length::Fixed(SIDEBAR_WIDTH))
            .height(Length::Fill)
            .style(panel(p, p.sidebar))
            .into()
    }

    fn view_list(&self) -> Element<'_, Message> {
        let p = self.palette;
        let rtl = i18n::is_rtl();
        let cols: Vec<Column> = if rtl {
            self.prefs.columns.iter().copied().rev().collect()
        } else {
            self.prefs.columns.clone()
        };

        // Too many columns for the window: the list scrolls sideways instead of squeezing names.
        let have = self.room().width - if self.sidebar_shown() { SIDEBAR_WIDTH + 1.0 } else { 0.0 };
        let need: f32 = cols.iter().map(|c| c.min_width()).sum();
        let sideways = need > have;

        let mut header = row![].align_y(Alignment::Center);
        for c in cols {
            let arrow = if self.prefs.sort == c {
                if self.prefs.sort_descending { "\u{E70D}" } else { "\u{E70E}" }
            } else {
                ""
            };
            header = header.push(
                button(
                    {
                        // Give the label room so it never wraps; the cell clips what doesn't fit.
                        let label = text(tr(c.label())).shaping(i18n::shaping()).size(11.5).wrapping(Wrapping::None);
                        if rtl {
                            // Right-aligned text needs a real width: in a sideways scroller it
                            // would be placed at infinity.
                            row![icon(arrow, 9.0, p.muted), label.width(Length::Fill).align_x(i18n::align_x())]
                        } else if i18n::active() {
                            let scroll = iced::widget::scrollable(label).direction(iced::widget::scrollable::Direction::Horizontal(
                                iced::widget::scrollable::Scrollbar::new().width(0).scroller_width(0).margin(0),
                            ));
                            row![icon(arrow, 9.0, p.muted), scroll]
                        } else {
                            row![label, icon(arrow, 9.0, p.muted)]
                        }
                    }
                        .spacing(6)
                        .align_y(Alignment::Center),
                )
                .clip(true)
                    .width(c.width())
                    .padding([3, 6])
                    .on_press(Message::SortBy(c))
                    .style(move |_t, status| button::Style {
                        background: Some(Background::Color(if status == button::Status::Hovered { p.hover } else { p.header })),
                        text_color: p.text,
                        border: Border { color: p.border, width: 0.5, radius: 0.0.into() },
                        ..Default::default()
                    }),
            );
        }

        let rows = self.visible();
        let body: Element<'_, Message> = if rows.is_empty() {
            let msg = tr(if self.downloads.is_empty() {
                "No downloads yet. Click “Add URL” (Ctrl+N), paste a link, or send one from your browser."
            } else {
                "Nothing matches this category or search."
            });
            let mut hint = column![text(msg).size(12).color(p.muted).shaping(crate::ui::i18n::shaping())].spacing(14).align_x(Alignment::Center);
            if self.downloads.is_empty() {
                hint = hint.push(
                    button(text(tr("Add to your browser…")).size(12).shaping(crate::ui::i18n::shaping()))
                        .padding([6, 14])
                        .on_press(Message::OpenExtension)
                        .style(secondary_button(p)),
                );
            }
            container(hint).padding(24).center_x(Length::Fill).into()
        } else {
            let mut list = column![];
            for (i, d) in rows.iter().enumerate() {
                list = list.push(self.view_row(d, i));
            }
            if sideways {
                use iced::widget::scrollable::{Anchor, Direction, Scrollbar};
                let anchor = if rtl { Anchor::End } else { Anchor::Start };
                let hidden = Scrollbar::new().width(0).scroller_width(0).margin(0).anchor(anchor);
                let header = scrollable(header.width(Length::Fixed(need))).id(list_header_id()).direction(Direction::Horizontal(hidden)).width(Length::Fill);
                let body = scrollable(list.width(Length::Fixed(need)))
                    .direction(Direction::Both { vertical: Scrollbar::new(), horizontal: Scrollbar::new().anchor(anchor) })
                    .on_scroll(|v| Message::ListScrolled(v.absolute_offset().x))
                    .width(Length::Fill)
                    .height(Length::Fill);
                return column![header, body].height(Length::FillPortion(3)).into();
            }
            scrollable(list).height(Length::Fill).into()
        };

        column![header, body].height(Length::FillPortion(3)).into()
    }

    fn view_row<'a>(&'a self, d: &'a DownloadSnapshot, index: usize) -> Element<'a, Message> {
        let p = self.palette;
        let selected = self.selected.contains(&d.id);
        let meta = self.meta.get(&d.id);
        let sc = status_color(p, d.status);

        let mut r = row![].align_y(Alignment::Center).height(Length::Fixed(row_height()));
        let cols: Vec<Column> = if i18n::is_rtl() {
            self.prefs.columns.iter().copied().rev().collect()
        } else {
            self.prefs.columns.clone()
        };
        for c in cols {
            let w = c.width();
            let el: Element<'a, Message> = match c {
                Column::FileName => {
                    let cat = FileCategory::from_filename(&d.filename);
                    let site_icon = self
                        .prefs
                        .show_site_icons
                        .then(|| url::Url::parse(&d.url).ok().and_then(|u| u.host_str().map(str::to_string)))
                        .flatten()
                        .and_then(|h| self.site_icons.get(&h).cloned().flatten());
                    let lead: Element<'a, Message> = match site_icon {
                        Some(h) => iced::widget::image(h).width(Length::Fixed(13.0)).height(Length::Fixed(13.0)).into(),
                        None => icon(cat.glyph(), 12.0, p.muted).into(),
                    };
                    container(i18n::row(vec![
                        container(lead)
                            .width(Length::Fixed(20.0))
                            .padding(Padding { top: 2.0, ..Padding::ZERO })
                            .into(),
                        text(&d.filename).size(11.5).wrapping(Wrapping::Glyph).align_x(i18n::align_x()).into(),
                    ]))
                    .width(w)
                    .height(Length::Fixed(row_height()))
                    .align_x(i18n::align_x())
                    .clip(true)
                    .padding(i18n::pad(4.0, 6.0, 0.0, 6.0))
                    .into()
                }
                Column::Type => cell(FileCategory::from_filename(&d.filename).label(), w, p.muted),
                Column::Size => cell(format::size(d.total_bytes), w, p.text),
                Column::Downloaded => cell(format::bytes(d.downloaded_bytes), w, p.text),
                Column::Progress => container(percent_bar(p, d.progress_percent, sc, 16.0)).width(w).padding([0, 6]).into(),
                Column::Status => cell(status_label(d), w, sc),
                Column::TimeLeft => cell(
                    if d.status == DownloadStatus::Downloading { format::eta(d.eta_seconds) } else { String::new() },
                    w,
                    p.text,
                ),
                Column::TransferRate => cell(format::rate(d.speed_bytes_per_sec), w, p.text),
                Column::Connections => cell(
                    if d.is_torrent && d.status == DownloadStatus::Downloading {
                        // seeds / peers
                        format!("{}/{}", d.seeds, d.peers)
                    } else if d.status == DownloadStatus::Downloading {
                        d.segments.iter().filter(|s| s.is_active).count().max(1).to_string()
                    } else {
                        String::new()
                    },
                    w,
                    p.text,
                ),
                Column::LastTry => cell(format::datetime(meta.and_then(|m| m.last_try_at)), w, p.muted),
                Column::Added => cell(format::datetime(meta.map(|m| m.added_at)), w, p.muted),
                Column::SavePath => cell(format::short_folder(&d.destination), w, p.muted),
                Column::Url => cell(&d.url, w, p.muted),
                Column::Priority => cell(self.queue_manager.priority(d.id).to_string(), w, p.muted),
            };
            r = r.push(el);
        }

        let bg = if selected {
            p.selection
        } else if index % 2 == 1 {
            p.row_alt
        } else {
            p.row
        };
        let styled = container(r).width(Length::Fill).style(move |_t| container::Style {
            background: Some(Background::Color(bg)),
            text_color: Some(p.text),
            border: Border {
                color: if selected { p.selection_border } else { Color::TRANSPARENT },
                width: if selected { 1.0 } else { 0.0 },
                radius: 0.0.into(),
            },
            ..Default::default()
        });

        mouse_area(styled)
            .on_press(Message::RowPressed(d.id))
            .on_right_press(Message::RowRightPressed(d.id))
            .into()
    }

    /// Downloads | Link Grabber | Search, above the main area.
    fn view_main_tabs(&self) -> Element<'_, Message> {
        let p = self.palette;
        let tab = |glyph: &'static str, label: String, t: MainTab| -> Element<'_, Message> {
            let active = self.main_tab == t;
            button(i18n::row(vec![icon(glyph, 13.0, if active { p.text } else { p.muted }).into(), text(label).size(12.5).shaping(i18n::shaping()).into()]).spacing(7).align_y(Alignment::Center))
                .padding([6, 16])
                .on_press(Message::SetMainTab(t))
                .style(move |_t: &iced::Theme, status| {
                    let hover = matches!(status, iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed);
                    iced::widget::button::Style {
                        background: Some(iced::Background::Color(if active { p.panel } else if hover { p.hover } else { p.toolbar })),
                        text_color: if active { p.text } else { p.muted },
                        border: iced::Border { color: if active { p.selection_border } else { p.border }, width: if active { 1.0 } else { 0.0 }, radius: 4.0.into() },
                        ..Default::default()
                    }
                })
                .into()
        };
        let waiting = self.link_grabber.rows.len();
        let search = if self.search_in_toolbar() { horizontal_space().into() } else { container(self.search_box(Length::Fill)).max_width(220.0).into() };
        container(
            i18n::row(vec![
                tab("\u{E896}", format!("{} ({})", tr("Downloads"), self.downloads.len()), MainTab::Downloads),
                tab("\u{E71B}", if waiting > 0 { format!("{} ({})", tr("Link Grabber"), waiting) } else { tr("Link Grabber") }, MainTab::LinkGrabber),
                tab("\u{E721}", tr("Search"), MainTab::Search),
                horizontal_space().into(),
                search,
            ])
            .spacing(4)
            .align_y(Alignment::Center),
        )
        .padding([5, 8])
        .width(Length::Fill)
        .style(panel(p, p.toolbar))
        .into()
    }

    fn view_details(&self) -> Element<'_, Message> {
        let p = self.palette;
        let room = self.room();
        let selected = self.selected_snaps();
        let one = match selected.as_slice() {
            [d] => Some(*d),
            _ => None,
        };
        let torrent = one.is_some_and(|d| d.is_torrent);
        // Framed tab buttons with icons, along the bottom (torrent-client style).
        let tab = |glyph: &'static str, label: &'static str, t: DetailsTab| -> Element<'_, Message> {
            let active = self.details_tab == t;
            let glyph = (room.width >= 640.0).then(|| icon(glyph, 12.0, if active { p.text } else { p.muted }).into());
            let label = text(tr(label)).size(11.5).wrapping(Wrapping::None).shaping(i18n::shaping()).into();
            button(
                i18n::row(glyph.into_iter().chain([label]).collect())
                    .spacing(6)
                    .align_y(Alignment::Center),
            )
            .padding([4, if room.width >= 640.0 { 12 } else { 7 }])
            .on_press(Message::SetDetailsTab(t))
            .style(move |_t: &iced::Theme, status| {
                let hover = matches!(status, iced::widget::button::Status::Hovered | iced::widget::button::Status::Pressed);
                iced::widget::button::Style {
                    background: Some(iced::Background::Color(if active { p.selection } else if hover { p.hover } else { p.toolbar })),
                    text_color: p.text,
                    border: iced::Border { color: if active { p.selection_border } else { p.border }, width: 1.0, radius: 3.0.into() },
                    ..Default::default()
                }
            })
            .into()
        };
        let mut tab_items = vec![tab("\u{E946}", "General", DetailsTab::General)];
        if torrent {
            tab_items.push(tab("\u{E707}", "Trackers", DetailsTab::Trackers));
            tab_items.push(tab("\u{E716}", "Peers", DetailsTab::Peers));
            tab_items.push(tab("\u{E774}", "HTTP Sources", DetailsTab::HttpSources));
            tab_items.push(tab("\u{E8B7}", "Content", DetailsTab::Content));
        } else {
            tab_items.push(tab("\u{E703}", "Connections", DetailsTab::Peers));
            tab_items.push(tab("\u{E774}", "HTTP Sources", DetailsTab::HttpSources));
        }
        tab_items.push(horizontal_space().into());
        tab_items.push(tab("\u{E9D9}", "Speed", DetailsTab::Speed));
        let tabs = i18n::row(tab_items).spacing(6).align_y(Alignment::Center);

        let content: Element<'_, Message> = if self.details_tab == DetailsTab::Speed {
            self.view_speed()
        } else {
            match (selected.as_slice(), one) {
                ([], _) => container(text(tr("Select a download to see its details. Double-click a row for all properties.")).shaping(i18n::shaping())
                    .size(11.5)
                    .color(p.muted)
                    .align_x(i18n::align_x()))
                    .width(Length::Fill)
                    .align_x(i18n::align_x())
                    .into(),
                (_, Some(d)) if d.is_torrent => {
                    let id = d.id;
                    match self.torrent_view.as_ref().filter(|(v, _)| *v == id).map(|(_, t)| t) {
                        None => container(text(tr("Loading torrent details… (a magnet link shows them once its metadata arrives)")).shaping(i18n::shaping()).size(11.5).color(p.muted).align_x(i18n::align_x())).width(Length::Fill).align_x(i18n::align_x()).into(),
                        Some(t) => match self.details_tab {
                            DetailsTab::Trackers => self.torrent_trackers(t),
                            DetailsTab::Peers => self.torrent_peers(t),
                            DetailsTab::Content => self.torrent_files(t),
                            DetailsTab::HttpSources => self.view_http_sources(id, true),
                            _ => column![self.torrent_general(id, t), self.torrent_pieces(t)].spacing(10).into(),
                        },
                    }
                }
                (_, Some(d)) => match self.details_tab {
                    DetailsTab::Peers => self.view_connections(d),
                    DetailsTab::HttpSources => self.view_http_sources(d.id, false),
                    _ => self.view_general(d),
                },
                (many, None) => {
                    let total: u64 = many.iter().map(|d| d.total_bytes).sum();
                    let done: u64 = many.iter().map(|d| d.downloaded_bytes).sum();
                    let speed: f64 = many.iter().map(|d| d.speed_bytes_per_sec).sum();
                    column![
                        text(format!("{} downloads selected", many.len())).size(12),
                        text(format!(
                            "{} of {} downloaded · {}",
                            format::bytes(done),
                            format::bytes(total),
                            if speed > 0.0 { format::rate(speed) } else { "idle".into() }
                        ))
                        .size(11.5)
                        .color(p.muted),
                    ]
                    .spacing(4)
                    .into()
                }
            }
        };

        container(
            column![
                scrollable(container(content).padding(Padding { top: 6.0, right: 14.0, bottom: 6.0, left: 4.0 })).height(Length::Fill),
                horizontal_rule(1),
                container(tabs).padding([5, 2]),
            ]
            .spacing(2),
        )
        .padding([4, 10])
        .width(Length::Fill)
        // Never more than its share, so the list stays usable in a small window.
        .height(Length::Fixed((if torrent { 260.0_f32 } else { 210.0 }).min(room.height * 0.5 - 40.0).max(100.0)))
        .style(panel(p, p.panel))
        .into()
    }

    /// HTTP Sources: a torrent's web seeds, or a file's address and its mirrors.
    fn view_http_sources(&self, id: crate::model::DownloadId, torrent: bool) -> Element<'_, Message> {
        let p = self.palette;
        let sources = self.queue_manager.http_sources(id);
        if sources.is_empty() {
            return container(
                text(if torrent { "This torrent has no HTTP sources (web seeds)." } else { "No address." })
                    .size(11.5)
                    .color(p.muted)
                    .align_x(i18n::align_x()),
            )
            .width(Length::Fill)
            .align_x(i18n::align_x())
            .into();
        }
        let mut col = column![text(if torrent { "Web seeds" } else { "Address and mirrors (Add dialog › Mirrors)" }).size(11).color(p.muted)].spacing(4).align_x(i18n::align_x());
        for (i, s) in sources.into_iter().enumerate() {
            let label = if torrent { "Web seed" } else if i == 0 { "Main" } else { "Mirror" };
            col = col.push(
                i18n::row(vec![
                    text(label).size(11).color(p.muted).width(Length::Fixed(70.0)).align_x(i18n::align_x()).into(),
                    text(s).size(11.5).wrapping(Wrapping::Glyph).align_x(i18n::align_x()).into(),
                ])
                .spacing(8),
            );
        }
        col.width(Length::Fill).into()
    }

    /// Speed: the whole app's download speed and the selected item's, last five minutes.
    fn view_speed(&self) -> Element<'_, Message> {
        let p = self.palette;
        let total = self.speed_total.back().copied().unwrap_or(0.0);
        let sel = self.speed_selected.back().copied().unwrap_or(0.0);
        let graph = crate::ui::speed_graph::SpeedGraph {
            total: self.speed_total.iter().copied().collect(),
            selected: if self.speed_selected_id.is_some() { self.speed_selected.iter().copied().collect() } else { Vec::new() },
            total_color: p.accent,
            selected_color: p.warning,
            grid_color: p.border,
            text_color: p.muted,
        };
        column![
            i18n::row(vec![
                icon("\u{E9D9}", 11.0, p.accent).into(),
                text(format!("All downloads {}", format::rate(total))).size(11.5).into(),
                Space::with_width(Length::Fixed(16.0)).into(),
                icon("\u{E9D9}", 11.0, p.warning).into(),
                text(if self.speed_selected_id.is_some() { format!("Selected {}", format::rate(sel)) } else { "Select a download to add its line".into() }).size(11.5).color(p.muted).into(),
            ])
            .spacing(6)
            .align_y(Alignment::Center),
            iced::widget::canvas(graph).width(Length::Fill).height(Length::Fixed(128.0)),
        ]
        .spacing(6)
        .align_x(i18n::align_x())
        .into()
    }

    /// The segment map: one bar per connection, sized by its share of the file.
    pub(super) fn segment_map<'a>(&self, d: &'a DownloadSnapshot) -> Element<'a, Message> {
        let p = self.palette;
        let sc = status_color(p, d.status);
        if d.segments.is_empty() || d.total_bytes == 0 {
            return percent_bar(p, d.progress_percent, sc, 18.0);
        }
        let mut segs: Vec<_> = d.segments.iter().collect();
        segs.sort_by_key(|s| s.start_offset);
        if i18n::is_rtl() {
            segs.reverse();
        }
        let mut map = row![].spacing(1);
        for s in segs {
            let share = ((s.total_bytes() as f64 / d.total_bytes as f64) * 1000.0).round().max(1.0) as u16;
            // Finished pieces take the row colour: green while downloading, grey once complete.
            let color = if s.is_completed || s.is_active { sc } else { p.muted };
            map = map.push(
                progress_bar(0.0..=1.0, s.progress_ratio())
                    .width(Length::FillPortion(share))
                    .height(Length::Fixed(18.0))
                    .style(move |_t| progress_bar::Style {
                        background: Background::Color(p.track),
                        bar: Background::Color(color),
                        border: Border { color: p.border, width: 0.5, radius: 0.0.into() },
                    }),
            );
        }
        map.into()
    }

    fn view_general<'a>(&'a self, d: &'a DownloadSnapshot) -> Element<'a, Message> {
        let p = self.palette;
        let kv = |k: &'static str, v: String| -> Element<'a, Message> {
            i18n::row(vec![
                text(tr(k)).size(11.5).color(p.muted).width(Length::Fixed(110.0)).shaping(i18n::shaping()).align_x(i18n::align_x()).into(),
                text(v).size(11.5).wrapping(Wrapping::WordOrGlyph).shaping(i18n::shaping()).align_x(i18n::align_x()).into(),
            ])
            .spacing(6)
            .into()
        };
        let resume = if d.segments.len() > 1 {
            "Yes (server accepts byte ranges)"
        } else if d.total_bytes == 0 {
            "Unknown until the server responds"
        } else {
            "Single connection"
        };
        let col1: Element<'a, Message> = column![
            kv("Status", status_label(d)),
            kv("File size", format::size(d.total_bytes)),
            kv("Downloaded", format!("{} ({:.1}%)", format::bytes(d.downloaded_bytes), d.progress_percent)),
            kv("Transfer rate", format::rate(d.speed_bytes_per_sec)),
            kv("Time left", format::eta(d.eta_seconds)),
        ]
        .spacing(3)
        .width(Length::FillPortion(2))
        .into();
        let col2: Element<'a, Message> = column![
            kv("Address", d.url.clone()),
            kv("Save to", d.destination.clone()),
            kv("Connections", format!("{} of {}", d.segments.iter().filter(|s| s.is_active).count(), d.segments.len().max(1))),
            kv("Resume", resume.to_string()),
        ]
        .spacing(3)
        .width(Length::FillPortion(3))
        .into();
        let mut col = column![
            self.segment_map(d),
            i18n::row(vec![col1, col2]).spacing(16),
        ]
        .spacing(8);
        if let Some(err) = &d.error_message {
            col = col.push(text(format!("Last error: {}", err)).size(11.5).color(p.danger));
            col = col.push_maybe(self.get_yt_dlp_button(Some(err)));
        }
        col.into()
    }

    /// "Get yt-dlp", next to an error that it solves.
    pub(super) fn get_yt_dlp_button(&self, error: Option<&str>) -> Option<Element<'_, Message>> {
        needs_yt_dlp(error).then(|| {
            button(text(tr("Get yt-dlp")).shaping(i18n::shaping()).size(11.5)).padding([4, 12]).on_press(Message::GetTool(crate::constants::HelperTool::YtDlp)).style(secondary_button(self.palette)).into()
        })
    }

    pub(super) fn view_connections<'a>(&'a self, d: &'a DownloadSnapshot) -> Element<'a, Message> {
        let p = self.palette;
        if d.segments.is_empty() {
            return container(
                text(tr("This download uses a single connection (no segment data yet, or the server doesn't support ranges)."))
                    .shaping(i18n::shaping())
                    .size(11.5)
                    .color(p.muted)
                    .align_x(i18n::align_x()),
            )
            .width(Length::Fill)
            .align_x(i18n::align_x())
            .into();
        }
        let h = |s: &'static str, w: f32| -> Element<'a, Message> {
            text(s).size(10.5).color(p.muted).width(Length::Fixed(w)).align_x(i18n::align_x()).into()
        };
        let mut col = column![i18n::row(vec![
            h("#", 34.0),
            h("Start", 96.0),
            h("End", 96.0),
            h("Downloaded", 150.0),
            h("Progress", 160.0),
            h("State", 80.0),
        ])]
        .spacing(2);
        let mut segs: Vec<_> = d.segments.iter().collect();
        segs.sort_by_key(|s| s.start_offset);
        for s in segs {
            let (state, color) = if s.is_completed {
                ("Done", p.success)
            } else if s.is_active {
                ("Receiving", p.accent)
            } else {
                ("Waiting", p.muted)
            };
            col = col.push(
                i18n::row(vec![
                    text(s.segment_id.to_string()).size(11.5).width(Length::Fixed(34.0)).align_x(i18n::align_x()).into(),
                    text(format::bytes(s.start_offset)).size(11.5).width(Length::Fixed(96.0)).align_x(i18n::align_x()).into(),
                    text(format::bytes(s.end_offset)).size(11.5).width(Length::Fixed(96.0)).align_x(i18n::align_x()).into(),
                    text(format!("{} / {}", format::bytes(s.downloaded_bytes), format::bytes(s.total_bytes())))
                        .size(11.5)
                        .width(Length::Fixed(150.0))
                        .align_x(i18n::align_x())
                        .into(),
                    container(percent_bar(p, s.progress_ratio() * 100.0, color, 14.0))
                        .width(Length::Fixed(150.0))
                        .padding(i18n::pad(0.0, 0.0, 0.0, 10.0))
                        .into(),
                    text(state).size(11.5).color(color).width(Length::Fixed(80.0)).align_x(i18n::align_x()).into(),
                ])
                .align_y(Alignment::Center),
            );
        }
        col.into()
    }

    fn view_status_bar(&self) -> Element<'_, Message> {
        let p = self.palette;
        let active = self.count(Filter::Downloading);
        let speed: f64 = self.downloads.iter().map(|d| d.speed_bytes_per_sec).sum();
        let extracting = crate::services::r#impl::extract_service_impl::extraction_progress();
        let note = match extracting.first() {
            Some((name, pct)) => format!("{} {}: {}%", tr("Extracting"), name, pct),
            None => self.status_note.clone().unwrap_or_else(|| tr("Ready")),
        };
        let sep = || -> Element<'_, Message> { container(vertical_rule(1)).height(Length::Fixed(14.0)).into() };
        let mut items: Vec<Element<'_, Message>> = vec![
                text(note).size(11.5).shaping(i18n::shaping()).into(),
                horizontal_space().into(),
                text(format!("{} {}", self.downloads.len(), tr("items"))).size(11.5).color(p.muted).shaping(i18n::shaping()).into(),
                sep(),
                text(format!("{} {}", active, tr("active"))).size(11.5).color(p.muted).shaping(i18n::shaping()).into(),
                sep(),
                text(match self.settings.effective_limit_bytes() {
                    0 => tr("No speed limit"),
                    b => format!("{} {}/s", tr("Limit"), format::bytes(b)),
                })
                .size(11.5).shaping(i18n::shaping())
                .color(p.muted)
                .into(),
                sep(),
                i18n::row(vec![
                    icon("\u{E896}", 11.0, p.accent).into(),
                    text(if speed > 0.0 { format::rate(speed) } else { "0 B/s".into() }).size(11.5).color(p.accent).into(),
                ])
                .spacing(4)
                .align_y(Alignment::Center)
                .into(),
        ];
        if self.room().width >= 700.0 {
            items.push(sep());
            items.push(text(format!("{}: {}", tr("Folder"), self.settings.download_dir)).size(11.5).shaping(i18n::shaping()).color(p.muted).wrapping(Wrapping::None).into());
        }
        container(
            i18n::row(items)
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding([3, 10])
        .width(Length::Fill)
        .style(panel(p, p.panel))
        .into()
    }

    // ---- menus ------------------------------------------------------------------------

    /// Hidden items (Options › Advanced) go; labels in the chosen language.
    fn localize_menu(&self, entries: Vec<MenuEntry>) -> Vec<MenuEntry> {
        let hidden = &self.prefs.hidden_menu_items;
        entries
            .into_iter()
            .filter(|e| !matches!(e, MenuEntry::Item { label, .. } if hidden.iter().any(|h| !h.is_empty() && h.eq_ignore_ascii_case(label))))
            .map(|e| match e {
                MenuEntry::Item { label, shortcut, msg, checked } => MenuEntry::Item { label: crate::ui::i18n::tr(&label), shortcut, msg, checked },
                MenuEntry::Heading(h) => MenuEntry::Heading(crate::ui::i18n::tr(&h)),
                other => other,
            })
            .collect()
    }

    fn menu_entries(&self, kind: MenuKind) -> Vec<MenuEntry> {
        use MenuEntry::*;
        let sel = self.selected_snaps();
        let one = sel.len() == 1;
        let first_done = sel.first().is_some_and(|d| d.status == DownloadStatus::Completed);
        let can_resume = sel
            .iter()
            .any(|d| matches!(d.status, DownloadStatus::Paused | DownloadStatus::Error | DownloadStatus::Queued));
        let can_pause = sel.iter().any(|d| d.status == DownloadStatus::Downloading);
        let any = !sel.is_empty();
        let item = |label: &str, key: &str, msg: Option<Message>| Item { label: label.into(), shortcut: key.into(), msg, checked: None };
        let check = |label: &str, on: bool, msg: Message| Item { label: label.into(), shortcut: String::new(), msg: Some(msg), checked: Some(on) };

        match kind {
            MenuKind::Tasks => vec![
                item("Add new download…", "Ctrl+N", Some(Message::OpenAddDialog)),
                item("Add batch download…", "Ctrl+B", Some(Message::OpenBatchDialog)),
                item("Add links from clipboard", "", Some(Message::BatchFromClipboard)),
                item("Link grabber…", "Ctrl+L", Some(Message::OpenLinkGrabber)),
                item("Site grabber…", "", Some(Message::OpenGrabber)),
                item("Create portable version…", "", Some(Message::CreatePortable)),
                item("Open another computer's RIDE…", "", Some(Message::OpenRemote)),
                Separator,
                item("Exit", "", Some(Message::Exit)),
            ],
            MenuKind::File => vec![
                item("Open", "", (one && first_done).then_some(Message::OpenFile)),
                item("Open folder", "", one.then_some(Message::OpenFolder)),
                item("Preview (play while downloading)", "", one.then_some(Message::Preview)),
                item("Copy address", "", any.then_some(Message::CopyUrls)),
                item("Open address in browser", "", one.then_some(Message::OpenAddressInBrowser)),
                item("Rename…", "", (one && !can_pause).then_some(Message::OpenPrompt(crate::ui::app::PromptKind::Rename))),
                item("Edit address…", "", (one && !first_done && !can_pause).then_some(Message::OpenPrompt(crate::ui::app::PromptKind::EditAddress))),
                item("Extract now", "", (one && first_done).then_some(Message::ExtractNow)),
                item("Comment…", "", one.then_some(Message::OpenPrompt(crate::ui::app::PromptKind::Comment))),
                item("Show archive contents", "", one.then_some(Message::ShowArchiveContents)),
                item("Test archive", "", (one && first_done).then_some(Message::TestArchive)),
                item("Speed limit for this download…", "", one.then_some(Message::OpenPrompt(crate::ui::app::PromptKind::SpeedLimit))),
                item("Convert to MP3", "", (one && first_done).then_some(Message::ConvertMp3)),
                item("Check for a newer version", "", (one && first_done).then_some(Message::CheckNewer)),
                item("Reset (start over)", "", (any && !can_pause).then_some(Message::ResetSelected)),
                item("Move up", "", any.then_some(Message::MoveSelected(crate::constants::MoveTo::Up))),
                item("Move down", "", any.then_some(Message::MoveSelected(crate::constants::MoveTo::Down))),
                item("Move to top", "", any.then_some(Message::MoveSelected(crate::constants::MoveTo::Top))),
                item("Move to bottom", "", any.then_some(Message::MoveSelected(crate::constants::MoveTo::Bottom))),
                Separator,
                item("Resume", "Ctrl+R", can_resume.then_some(Message::ResumeSelected)),
                item("Pause", "Ctrl+P", can_pause.then_some(Message::PauseSelected)),
                item("Force start (ignore the limit)", "", can_resume.then_some(Message::ForceStartSelected)),
                check("Stop after this download", one && sel.first().map(|d| d.id) == self.queue_manager.stop_sign(), Message::StopAfterThis),
                check("Skip (Resume all leaves it)", one && sel.first().is_some_and(|d| self.queue_manager.is_skipped(d.id)), Message::SkipSelected(!(one && sel.first().is_some_and(|d| self.queue_manager.is_skipped(d.id))))),
                Separator,
                item("Remove…", "Del", any.then_some(Message::RequestDeleteSelected)),
                item("Download window / properties", "Enter", any.then_some(Message::ShowProperties)),
                item("Tags…", "", any.then_some(Message::OpenEditTags)),
                item("Category (save folder)…", "", any.then_some(Message::OpenCategory)),
                Separator,
                item("Export download list…", "", Some(Message::ExportList)),
                item("Import download list…", "", Some(Message::ImportList)),
                item("Export settings…", "", Some(Message::ExportSettings)),
                item("Import settings…", "", Some(Message::ImportSettings)),
                Separator,
                Heading("Priority".into()),
                check_priority(self, crate::constants::Priority::High, any),
                check_priority(self, crate::constants::Priority::Normal, any),
                check_priority(self, crate::constants::Priority::Low, any),
            ],
            MenuKind::Downloads => {
                let mut v = vec![
                item("Resume all", "", Some(Message::ResumeAll)),
                item("Pause all", "", Some(Message::PauseAll)),
                item("Reconnect now (new IP)", "", Some(Message::ReconnectNow)),
                Separator,
                Heading("Speed mode".into()),
                ];
                v.insert(3, item("Scheduler…", "", Some(Message::OpenScheduler)));
                for &m in crate::constants::SpeedMode::ALL {
                    v.push(Item {
                        label: if m == crate::constants::SpeedMode::Custom {
                            format!("Custom ({} KB/s)", self.settings.speed_limit_k_bps.max(0))
                        } else {
                            m.to_string()
                        },
                        shortcut: String::new(),
                        msg: Some(Message::SetSpeedMode(m)),
                        checked: Some(self.settings.speed_mode == m),
                    });
                }
                v.push(Separator);
                v.extend(vec![
                item("Remove all completed…", "", Some(Message::RequestDeleteCompleted)),
                item("Remove finished downloads whose files are gone", "", Some(Message::RemoveMissingFiles)),
                item(
                    "Abort extraction",
                    "",
                    (!crate::services::r#impl::extract_service_impl::extraction_progress().is_empty()).then_some(Message::AbortExtraction),
                ),
                Separator,
                item("Find", "Ctrl+F", Some(Message::FocusSearch)),
                item("Select all", "Ctrl+A", Some(Message::SelectAll)),
                Separator,
                item("Options…", "Ctrl+O", Some(Message::OpenOptions)),
                ]);
                v
            }
            MenuKind::Torrent => {
                let torrent = sel.first().filter(|d| d.is_torrent && sel.len() == 1);
                let tid = torrent.map(|d| d.id);
                let view = tid.and_then(|id| self.torrent_view.as_ref().filter(|(v, _)| *v == id).map(|(_, d)| d));
                let seq = view.map(|d| d.sequential).unwrap_or(false);
                let first_last = view.map(|d| d.first_last_pieces).unwrap_or(false);
                let super_seed = view.map(|d| d.super_seeding).unwrap_or(false);
                vec![
                    item("Add magnet or .torrent link…", "Ctrl+N", Some(Message::OpenAddDialog)),
                    item("Create torrent…", "", Some(Message::OpenCreateTorrent)),
                    item("Search torrents…", "", Some(Message::OpenSearch)),
                    Separator,
                    Heading("Selected torrent".into()),
                    item("Torrent details…", "Enter", tid.map(|id| Message::OpenTorrentDetails(id, crate::ui::torrent_ui::TorrentTab::General))),
                    item("Files and priorities…", "", tid.map(|id| Message::OpenTorrentDetails(id, crate::ui::torrent_ui::TorrentTab::Files))),
                    item("Trackers… (add / reannounce)", "", tid.map(|id| Message::OpenTorrentDetails(id, crate::ui::torrent_ui::TorrentTab::Trackers))),
                    item("Peers…", "", tid.map(|id| Message::OpenTorrentDetails(id, crate::ui::torrent_ui::TorrentTab::Peers))),
                    Item {
                        label: "Download in order (sequential)".into(),
                        shortcut: String::new(),
                        msg: tid.map(|id| Message::TorrentSequential(id, !seq)),
                        checked: Some(seq),
                    },
                    item("Force recheck", "", tid.map(Message::TorrentRecheck)),
                    item("Force start (skip the queue)", "", tid.map(Message::TorrentForceStart)),
                    Item {
                        label: "First and last pieces first".into(),
                        shortcut: String::new(),
                        msg: tid.map(|id| Message::TorrentFirstLast(id, !first_last)),
                        checked: Some(first_last),
                    },
                    Item {
                        label: "Super seeding".into(),
                        shortcut: String::new(),
                        msg: tid.map(|id| Message::TorrentSuperSeeding(id, !super_seed)),
                        checked: Some(super_seed),
                    },
                    item("Force reannounce", "", tid.map(Message::TorrentReannounce)),
                    Separator,
                    item("Show torrents only", "", Some(Message::SelectFilter(Filter::Torrents))),
                    item("Torrent settings…", "", Some(Message::OpenTorrentSettings)),
                ]
            }
            MenuKind::View => {
                let mut v = vec![
                    check("Categories pane", self.prefs.show_categories, Message::ToggleCategories),
                    check("Details pane", self.prefs.show_details, Message::ToggleDetails),
                    Separator,
                    // Theme and colours live in Options › Appearance.
                    item("Theme and colours…", "", Some(Message::OpenAppearance)),
                    item("Zoom in", "Ctrl+=", Some(Message::Zoom(1))),
                    item("Zoom out", "Ctrl+-", Some(Message::Zoom(-1))),
                    item("Actual size", "Ctrl+0", Some(Message::Zoom(0))),
                    Separator,
                    Heading("Columns".into()),
                ];
                for c in Column::ALL.into_iter().filter(|c| c.hideable()) {
                    v.push(check(c.label(), self.prefs.columns.contains(&c), Message::ToggleColumn(c)));
                }
                v
            }
            MenuKind::Help => vec![
                item("Statistics…", "", Some(Message::OpenStatistics)),
                item("Plugins…", "", Some(Message::OpenPlugins)),
                item("Add to your browser…", "", Some(Message::OpenExtension)),
                item("Check for updates", "", Some(Message::CheckUpdates)),
                item(
                    &self.update.as_ref().map(|r| format!("Download version {}…", r.version)).unwrap_or_else(|| "Download update…".into()),
                    "",
                    self.update.is_some().then_some(Message::OpenUpdatePage),
                ),
                item("Keyboard shortcuts & about…", "", Some(Message::OpenAbout)),
            ],
        }
    }

    fn view_menu_popup(&self, entries: Vec<MenuEntry>) -> Element<'_, Message> {
        let p = self.palette;
        let mut col = column![].spacing(0).width(Length::Fixed(MENU_WIDTH));
        for e in entries {
            col = col.push(match e {
                MenuEntry::Separator => Element::from(container(horizontal_rule(1)).padding([3, 6])),
                MenuEntry::Heading(h) => container(
                    text(h).size(10.5).color(p.muted).shaping(i18n::shaping()).align_x(i18n::align_x()),
                )
                .width(Length::Fill)
                .align_x(i18n::align_x())
                .padding([4, 12])
                .into(),
                MenuEntry::Item { label, shortcut, msg, checked } => {
                    let enabled = msg.is_some();
                    let mark = match checked {
                        Some(true) => "\u{E73E}",
                        _ => "",
                    };
                    button(
                        i18n::row(vec![
                            icon(mark, 11.0, p.text).width(Length::Fixed(20.0)).into(),
                            text(label).size(12).color(if enabled { p.text } else { p.muted }).shaping(i18n::shaping()).into(),
                            horizontal_space().into(),
                            text(shortcut).size(10.5).color(p.muted).into(),
                        ])
                        .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([4, 8])
                    .on_press_maybe(msg)
                    .style(flat_button(p, false))
                    .into()
                }
            });
        }
        // Taller than the window: the menu scrolls.
        let bar = iced::widget::scrollable::Scrollbar::new().width(6).scroller_width(6);
        container(scrollable(col).direction(iced::widget::scrollable::Direction::Vertical(bar)))
            .padding(4)
            .style(move |_t| container::Style {
                background: Some(Background::Color(p.background)),
                text_color: Some(p.text),
                border: Border { color: p.border, width: 1.0, radius: 4.0.into() },
                shadow: iced::Shadow {
                    color: Color { a: 0.25, ..Color::BLACK },
                    offset: iced::Vector::new(0.0, 3.0),
                    blur_radius: 10.0,
                },
            })
            .into()
    }

    fn view_dialog_layer<'a>(&'a self, dialog: &'a Dialog) -> Element<'a, Message> {
        let p = self.palette;
        let inner = self.view_dialog(dialog);
        opaque(
            mouse_area(
                container(opaque(inner))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .center_x(Length::Fill)
                    .center_y(Length::Fill)
                    .style(move |_t| container::Style {
                        background: Some(Background::Color(p.overlay)),
                        ..Default::default()
                    }),
            ),
        )
    }
}

/// About how tall the menu is (`view_menu_popup`'s text sizes and padding).
fn menu_height(entries: &[MenuEntry]) -> f32 {
    let entry = |e: &MenuEntry| match e {
        // A long label takes a second line.
        MenuEntry::Item { label, .. } if label.chars().count() > 38 => 39.5,
        MenuEntry::Item { .. } => 24.0,
        MenuEntry::Heading(_) => 22.0,
        MenuEntry::Separator => 7.0,
    };
    8.0 + entries.iter().map(entry).sum::<f32>()
}

pub(super) enum MenuEntry {
    Item { label: String, shortcut: String, msg: Option<Message>, checked: Option<bool> },
    Heading(String),
    Separator,
}


/// A checkable Priority entry for the File / context menu.
fn check_priority(app: &IcedApp, prio: crate::constants::Priority, enabled: bool) -> MenuEntry {
    let current = app.selected.first().map(|id| app.queue_manager.priority(*id));
    MenuEntry::Item {
        label: prio.to_string(),
        shortcut: String::new(),
        msg: enabled.then_some(Message::SetPriority(prio)),
        checked: Some(current == Some(prio)),
    }
}
