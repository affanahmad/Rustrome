//! The browser's own pages: new tab, history, bookmarks, downloads, settings and about.

use chrono::{DateTime, Local, NaiveDate};
use egui::{
    ComboBox, CornerRadius, FontId, Frame, Id, Margin, Rect, RichText, ScrollArea, Sense, TextEdit,
    Ui, Vec2, pos2, vec2,
};
use rustrome_core::downloads::DownloadState;
use rustrome_core::history::{HistoryEntry, Visit};
use rustrome_core::internal::InternalPage;
use rustrome_core::search::SearchEngine;
use rustrome_core::settings::{Startup, ThemeChoice};
use rustrome_core::{site, zoom};
use url::Url;

use super::icons::{self, Icon};
use super::theme::Palette;
use super::{View, describe_download, widgets};
use crate::command::{ClearData, Command, OpenIn};

const HISTORY_LIMIT: usize = 500;

#[derive(Default)]
pub struct PagesState {
    /// Query results are kept until something changes, to avoid a query for every frame.
    top_sites: Option<Vec<HistoryEntry>>,
    visits: Option<Vec<Visit>>,
    history_query: String,
    bookmark_query: String,
    editing: Option<EditedBookmark>,
    clear: ClearDialog,
}

impl PagesState {
    pub fn ask_to_clear_data(&mut self) {
        self.clear.open = true;
    }

    /// Read history again the next time it is shown.
    pub fn refresh(&mut self) {
        self.top_sites = None;
        self.visits = None;
    }
}

struct EditedBookmark {
    id: u64,
    title: String,
    url: String,
}

struct ClearDialog {
    open: bool,
    range: usize,
    history: bool,
    cookies: bool,
    cache: bool,
}

impl Default for ClearDialog {
    fn default() -> Self {
        Self {
            open: false,
            range: 0,
            history: true,
            cookies: true,
            cache: true,
        }
    }
}

const CLEAR_RANGES: [(&str, Option<i64>); 5] = [
    ("Last hour", Some(3600)),
    ("Last 24 hours", Some(24 * 3600)),
    ("Last 7 days", Some(7 * 24 * 3600)),
    ("Last 4 weeks", Some(28 * 24 * 3600)),
    ("All time", None),
];

pub fn show(ui: &mut Ui, area: Rect, page: InternalPage, view: &mut View<'_>) {
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(area).id_salt(page.host()),
        |ui| match page {
            InternalPage::NewTab => new_tab(ui, area, view),
            _ => {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    let width = (area.width() - 48.0).clamp(200.0, 760.0);
                    let margin = ((area.width() - width) / 2.0).max(0.0);
                    ui.horizontal_top(|ui| {
                        ui.add_space(margin);
                        ui.vertical(|ui| {
                            ui.set_width(width);
                            ui.add_space(28.0);
                            ui.label(RichText::new(page.title()).size(24.0));
                            ui.add_space(12.0);
                            match page {
                                InternalPage::History => history(ui, view),
                                InternalPage::Bookmarks => bookmarks(ui, view),
                                InternalPage::Downloads => downloads(ui, view),
                                InternalPage::Settings => settings(ui, view),
                                InternalPage::Version => version(ui, view),
                                InternalPage::NewTab => {}
                            }
                            ui.add_space(40.0);
                        });
                    });
                });
            }
        },
    );
    if view.state.pages.clear.open {
        clear_dialog(ui, view);
    }
}

fn new_tab(ui: &mut Ui, area: Rect, view: &mut View<'_>) {
    let palette = view.palette;
    let center = area.center().x;
    let mut y = area.top() + (area.height() * 0.16).clamp(20.0, 150.0);

    if view.profile.is_incognito() {
        incognito_notice(ui, pos2(center, y), area, &palette);
        return;
    }

    // The word mark is centred together with the logo in front of it.
    let font = FontId::proportional(58.0);
    let galley = ui
        .painter()
        .layout_no_wrap("Rustrome".into(), font, palette.text);
    let logo = 62.0;
    let left = center - (galley.size().x + logo + 16.0) / 2.0;
    let logo_rect = Rect::from_min_size(pos2(left, y + 4.0), Vec2::splat(logo));
    icons::paint(ui.painter(), logo_rect, Icon::Logo, palette.text);
    let text_y = logo_rect.center().y - galley.size().y / 2.0;
    ui.painter()
        .galley(pos2(left + logo + 16.0, text_y), galley, palette.text);
    y += logo + 44.0;

    let width = (area.width() - 48.0).min(560.0);
    let search = Rect::from_min_size(pos2(center - width / 2.0, y), vec2(width, 46.0));
    let response = ui.interact(search, Id::new("new-tab-search"), Sense::click());
    let fill = if response.hovered() {
        palette.control
    } else {
        palette.card
    };
    ui.painter()
        .rect_filled(search, CornerRadius::same(23), fill);
    ui.painter().rect_stroke(
        search,
        CornerRadius::same(23),
        (1.0, palette.border),
        egui::StrokeKind::Inside,
    );
    let icon = Rect::from_center_size(search.left_center() + vec2(26.0, 0.0), Vec2::splat(18.0));
    icons::paint(ui.painter(), icon, Icon::Search, palette.muted);
    let hint = format!(
        "Search {} or type a URL",
        view.profile.settings.search_engine.name()
    );
    let start = search.left_center() + vec2(48.0, 0.0);
    widgets::text_in(
        ui,
        start,
        width - 60.0,
        &hint,
        FontId::proportional(15.0),
        palette.muted,
    );
    if response.on_hover_cursor(egui::CursorIcon::Text).clicked() {
        view.commands.push(Command::FocusOmnibox);
    }
    y += 46.0 + 36.0;

    let sites = view
        .state
        .pages
        .top_sites
        .get_or_insert_with(|| view.profile.history.top_sites(8));
    let tile = vec2(112.0, 104.0);
    let columns = ((width / tile.x) as usize).clamp(1, 4);
    for (row, entries) in sites.chunks(columns).enumerate() {
        let row_width = entries.len() as f32 * tile.x;
        for (column, entry) in entries.iter().enumerate() {
            let position = pos2(
                center - row_width / 2.0 + column as f32 * tile.x,
                y + row as f32 * tile.y,
            );
            let rect = Rect::from_min_size(position, tile);
            if rect.bottom() > area.bottom() {
                return;
            }
            site_tile(ui, rect, entry, &palette, &mut view.commands);
        }
    }
}

fn site_tile(
    ui: &Ui,
    rect: Rect,
    entry: &HistoryEntry,
    palette: &Palette,
    commands: &mut Vec<Command>,
) {
    let response = ui.interact(
        rect,
        Id::new(("top-site", entry.url.as_str())),
        Sense::click(),
    );
    if response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink(2.0), CornerRadius::same(10), palette.hover);
    }
    let host = entry.url.host_str().unwrap_or_default();
    let name = host.strip_prefix("www.").unwrap_or(host);
    let circle =
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 38.0), Vec2::splat(48.0));
    ui.painter()
        .circle_filled(circle.center(), 24.0, palette.control);
    widgets::site_badge(ui, circle.shrink(10.0), name);
    let title = if entry.title.is_empty() {
        name
    } else {
        entry.title.as_str()
    };
    let mut job = egui::text::LayoutJob::simple_singleline(
        widgets::single_line(title),
        FontId::proportional(12.5),
        palette.text,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(rect.width() - 16.0);
    let galley = ui.painter().layout_job(job);
    let position = pos2(rect.center().x - galley.size().x / 2.0, rect.top() + 74.0);
    ui.painter().galley(position, galley, palette.text);
    if response.clicked() {
        let new_tab = ui.input(|input| input.modifiers.command);
        let target = if new_tab {
            OpenIn::BackgroundTab
        } else {
            OpenIn::CurrentTab
        };
        commands.push(Command::Open(entry.url.clone(), target));
    } else if response.middle_clicked() {
        commands.push(Command::Open(entry.url.clone(), OpenIn::BackgroundTab));
    }
    response.on_hover_text(site::display_url(&entry.url));
}

fn incognito_notice(ui: &mut Ui, top: egui::Pos2, area: Rect, palette: &Palette) {
    let icon = Rect::from_center_size(top + vec2(0.0, 30.0), Vec2::splat(72.0));
    icons::paint(ui.painter(), icon, Icon::Incognito, palette.accent);
    let width = (area.width() - 48.0).min(560.0);
    let text = Rect::from_min_size(pos2(top.x - width / 2.0, top.y + 90.0), vec2(width, 300.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(text), |ui| {
        ui.label(RichText::new("You’ve gone incognito").size(24.0));
        ui.add_space(8.0);
        ui.label(
            "Rustrome will forget the pages you visit here, together with their cookies and \
             site data, as soon as you close this window. Files you download are kept.",
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Websites, your network and your internet provider can still see what you do.",
            )
            .color(palette.muted),
        );
    });
}

fn card(ui: &mut Ui, palette: &Palette, content: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(palette.card)
        .corner_radius(CornerRadius::same(12))
        .stroke((1.0, palette.border))
        .inner_margin(Margin::symmetric(16, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            content(ui);
        });
    ui.add_space(12.0);
}

fn local_time(timestamp: i64) -> DateTime<Local> {
    DateTime::from_timestamp(timestamp, 0)
        .unwrap_or_default()
        .with_timezone(&Local)
}

fn day_heading(day: NaiveDate, today: NaiveDate) -> String {
    let date = day.format("%A, %-d %B %Y");
    match today.signed_duration_since(day).num_days() {
        0 => format!("Today – {date}"),
        1 => format!("Yesterday – {date}"),
        _ => date.to_string(),
    }
}

fn history(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let state = &mut view.state.pages;
    ui.horizontal(|ui| {
        let field = TextEdit::singleline(&mut state.history_query)
            .hint_text("Search history")
            .desired_width(320.0);
        if ui.add(field).changed() {
            state.visits = None;
        }
        if ui.button("Clear browsing data…").clicked() {
            state.clear.open = true;
        }
    });
    ui.add_space(12.0);
    let history = &view.profile.history;
    let query = &state.history_query;
    let visits = state.visits.get_or_insert_with(|| {
        history
            .visits(query, HISTORY_LIMIT)
            .unwrap_or_else(|error| {
                log::error!("Could not read history: {error}");
                Vec::new()
            })
    });
    if visits.is_empty() {
        let text = if query.trim().is_empty() {
            "Pages you visit will be listed here."
        } else {
            "No pages match your search."
        };
        ui.label(RichText::new(text).color(palette.muted));
        return;
    }
    let today = Local::now().date_naive();
    let commands = &mut view.commands;
    for day in
        visits.chunk_by(|a, b| local_time(a.time).date_naive() == local_time(b.time).date_naive())
    {
        card(ui, &palette, |ui| {
            let date = local_time(day[0].time).date_naive();
            ui.label(RichText::new(day_heading(date, today)).strong());
            ui.add_space(4.0);
            for visit in day {
                let time = local_time(visit.time).format("%H:%M").to_string();
                let title = visit.title.clone();
                let row = Row {
                    id: Id::new(("visit", visit.id)),
                    lead: Some(time),
                    title: &title,
                    url: &visit.url,
                    buttons: &[(Icon::Close, "Remove from history")],
                };
                if row.show(ui, &palette, commands).is_some() {
                    commands.push(Command::DeleteVisit(visit.id));
                }
            }
        });
    }
}

/// A line that links to a page, with buttons at the end.
struct Row<'a> {
    id: Id,
    lead: Option<String>,
    title: &'a str,
    url: &'a Url,
    buttons: &'a [(Icon, &'a str)],
}

impl Row<'_> {
    /// Returns the index of the button that was clicked.
    fn show(&self, ui: &mut Ui, palette: &Palette, commands: &mut Vec<Command>) -> Option<usize> {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            return None;
        }
        let response = ui.interact(rect, self.id, Sense::click());
        if response.hovered() {
            ui.painter().rect_filled(
                rect.expand2(vec2(8.0, 0.0)),
                CornerRadius::same(6),
                palette.hover,
            );
        }
        let mut left = rect.left();
        if let Some(lead) = &self.lead {
            let font = FontId::proportional(12.5);
            widgets::text_in(ui, rect.left_center(), 50.0, lead, font, palette.muted);
            left += 54.0;
        }
        let badge = Rect::from_center_size(pos2(left + 9.0, rect.center().y), Vec2::splat(18.0));
        let host = self.url.host_str().unwrap_or("file");
        widgets::site_badge(ui, badge, host.strip_prefix("www.").unwrap_or(host));
        left += 28.0;

        let mut clicked = None;
        let mut right = rect.right();
        for (index, (icon, label)) in self.buttons.iter().enumerate().rev() {
            let button =
                Rect::from_center_size(pos2(right - 13.0, rect.center().y), Vec2::splat(26.0));
            let response = ui.interact(button, self.id.with(index), Sense::click());
            widgets::paint_icon_button(ui, palette, button, &response, *icon, true, 14.0);
            if response.on_hover_text(*label).clicked() {
                clicked = Some(index);
            }
            right = button.left() - 2.0;
        }

        let room = right - left - 8.0;
        let address = site::display_url(self.url);
        let mut start = left;
        if !self.title.is_empty() {
            let font = FontId::proportional(13.5);
            let position = pos2(left, rect.center().y);
            let title = widgets::text_in(ui, position, room * 0.62, self.title, font, palette.text);
            start = title.right() + 12.0;
        }
        let font = FontId::proportional(12.5);
        widgets::text_in(
            ui,
            pos2(start, rect.center().y),
            right - 8.0 - start,
            &address,
            font,
            palette.muted,
        );

        if clicked.is_none() {
            if response.middle_clicked() {
                commands.push(Command::Open(self.url.clone(), OpenIn::BackgroundTab));
            } else if response.clicked() {
                let new_tab = ui.input(|input| input.modifiers.command);
                let target = if new_tab {
                    OpenIn::BackgroundTab
                } else {
                    OpenIn::CurrentTab
                };
                commands.push(Command::Open(self.url.clone(), target));
            }
        }
        response.on_hover_cursor(egui::CursorIcon::PointingHand);
        clicked
    }
}

fn bookmarks(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let editable = !view.profile.is_incognito();
    let state = &mut view.state.pages;
    ui.add(
        TextEdit::singleline(&mut state.bookmark_query)
            .hint_text("Search bookmarks")
            .desired_width(320.0),
    );
    ui.add_space(12.0);
    let bookmarks = &mut view.profile.bookmarks;
    if bookmarks.entries().is_empty() {
        let text = "Click the star in the address bar to bookmark a page.";
        ui.label(RichText::new(text).color(palette.muted));
        return;
    }

    enum Change {
        Edit(EditedBookmark),
        Save(u64, String, Url),
        Move(u64, usize),
        Remove(u64),
        StopEditing,
    }
    let mut change = None;
    let searching = !state.bookmark_query.trim().is_empty();
    let commands = &mut view.commands;
    card(ui, &palette, |ui| {
        let mut found = false;
        for (index, bookmark) in bookmarks.search(&state.bookmark_query).enumerate() {
            found = true;
            if let Some(edited) = state
                .editing
                .as_mut()
                .filter(|edited| edited.id == bookmark.id)
            {
                ui.horizontal(|ui| {
                    ui.set_height(34.0);
                    ui.add(
                        TextEdit::singleline(&mut edited.title)
                            .hint_text("Name")
                            .desired_width(200.0),
                    );
                    let width = (ui.available_width() - 130.0).max(80.0);
                    ui.add(
                        TextEdit::singleline(&mut edited.url)
                            .hint_text("URL")
                            .desired_width(width),
                    );
                    let url = Url::parse(edited.url.trim()).ok();
                    if ui
                        .add_enabled(url.is_some(), egui::Button::new("Save"))
                        .clicked()
                        && let Some(url) = url
                    {
                        change = Some(Change::Save(bookmark.id, edited.title.clone(), url));
                    }
                    if ui.button("Cancel").clicked() {
                        change = Some(Change::StopEditing);
                    }
                });
                continue;
            }
            // Moving only makes sense while the whole list is visible.
            let buttons: &[(Icon, &str)] = match (editable, searching) {
                (false, _) => &[],
                (true, true) => &[(Icon::Edit, "Edit"), (Icon::Trash, "Remove")],
                (true, false) => &[
                    (Icon::Edit, "Edit"),
                    (Icon::Trash, "Remove"),
                    (Icon::Up, "Move up"),
                    (Icon::Down, "Move down"),
                ],
            };
            let row = Row {
                id: Id::new(("bookmark", bookmark.id)),
                lead: None,
                title: &bookmark.title,
                url: &bookmark.url,
                buttons,
            };
            match row.show(ui, &palette, commands) {
                Some(0) => {
                    change = Some(Change::Edit(EditedBookmark {
                        id: bookmark.id,
                        title: bookmark.title.clone(),
                        url: bookmark.url.to_string(),
                    }));
                }
                Some(1) => change = Some(Change::Remove(bookmark.id)),
                Some(2) => change = Some(Change::Move(bookmark.id, index.saturating_sub(1))),
                Some(_) => change = Some(Change::Move(bookmark.id, index + 1)),
                None => {}
            }
        }
        if !found {
            ui.label(RichText::new("No bookmarks match your search.").color(palette.muted));
        }
    });
    match change {
        None => return,
        Some(Change::Edit(edited)) => {
            state.editing = Some(edited);
            return;
        }
        Some(Change::StopEditing) => {
            state.editing = None;
            return;
        }
        Some(Change::Save(id, title, url)) => {
            state.editing = None;
            bookmarks.edit(id, &title, url);
        }
        Some(Change::Move(id, position)) => bookmarks.move_to(id, position),
        Some(Change::Remove(id)) => bookmarks.remove(id),
    }
    commands.push(Command::BookmarksChanged);
}

fn downloads(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let commands = &mut view.commands;
    let items = view.downloads.items();
    if items.is_empty() {
        ui.label(RichText::new("Files you download will be listed here.").color(palette.muted));
        return;
    }
    if items.iter().any(|item| !item.is_active()) && ui.button("Clear all").clicked() {
        commands.push(Command::ClearDownloads);
    }
    ui.add_space(12.0);
    for item in items.iter().rev() {
        let is_complete = item.state == DownloadState::Complete;
        let exists = is_complete && item.path.exists();
        card(ui, &palette, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(36.0, 48.0), Sense::hover());
                let icon = Rect::from_center_size(rect.center(), Vec2::splat(26.0));
                icons::paint(ui.painter(), icon, Icon::Document, palette.muted);
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 220.0).max(120.0));
                    ui.spacing_mut().item_spacing.y = 3.0;
                    let mut name = RichText::new(item.file_name()).size(14.5);
                    if exists {
                        name = name.color(palette.accent);
                    } else if is_complete {
                        name = name.strikethrough();
                    }
                    let name = ui.add(egui::Label::new(name).truncate().sense(Sense::click()));
                    if exists
                        && name
                            .on_hover_cursor(egui::CursorIcon::PointingHand)
                            .clicked()
                    {
                        commands.push(Command::OpenFile(item.path.clone()));
                    }
                    let status = if is_complete && !exists {
                        "The file was moved or deleted".into()
                    } else {
                        describe_download(item)
                    };
                    let small = |text: String| RichText::new(text).size(12.0).color(palette.muted);
                    ui.add(egui::Label::new(small(status)).truncate());
                    ui.add(egui::Label::new(small(item.url.clone())).truncate());
                    if let Some(fraction) = item.fraction().filter(|_| item.is_active()) {
                        ui.add(egui::ProgressBar::new(fraction).desired_height(4.0));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if item.is_active() {
                        if ui.button("Cancel").clicked() {
                            commands.push(Command::CancelDownload(item.id));
                        }
                        return;
                    }
                    let remove = widgets::sized_icon_button(
                        ui,
                        &palette,
                        Icon::Close,
                        "Remove from list",
                        true,
                        26.0,
                        14.0,
                    );
                    if remove.clicked() {
                        commands.push(Command::RemoveDownload(item.id));
                    }
                    if exists {
                        if ui.button("Show in folder").clicked() {
                            commands.push(Command::ShowInFolder(item.path.clone()));
                        }
                    } else if Url::parse(&item.url).is_ok_and(|url| url.scheme() != "blob")
                        && ui.button("Try again").clicked()
                    {
                        commands.push(Command::RetryDownload(item.id));
                    }
                });
            });
        });
    }
}

/// A setting: its name and explanation on the left, and the control on the right.
fn setting(
    ui: &mut Ui,
    palette: &Palette,
    name: &str,
    detail: &str,
    control: impl FnOnce(&mut Ui),
) {
    ui.horizontal(|ui| {
        ui.set_min_height(38.0);
        ui.vertical(|ui| {
            ui.set_width((ui.available_width() - 250.0).max(160.0));
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add_space(if detail.is_empty() { 10.0 } else { 3.0 });
            ui.label(name);
            if !detail.is_empty() {
                ui.label(RichText::new(detail).size(12.0).color(palette.muted));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), control);
    });
    ui.add_space(4.0);
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)]) {
    let current = options
        .iter()
        .find(|(option, _)| option == value)
        .map_or("", |(_, name)| name);
    ComboBox::from_id_salt(id)
        .width(190.0)
        .selected_text(current)
        .show_ui(ui, |ui| {
            for (option, name) in options {
                ui.selectable_value(value, *option, *name);
            }
        });
}

fn settings(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let commands = &mut view.commands;
    if view.profile.is_incognito() {
        let text = "Settings are read-only in incognito. Open a regular window to change them.";
        ui.label(RichText::new(text).color(palette.muted));
        ui.add_space(12.0);
        ui.disable();
    }
    let before = view.profile.settings.clone();
    let settings = &mut view.profile.settings;

    ui.label(RichText::new("Appearance").strong());
    card(ui, &palette, |ui| {
        setting(ui, &palette, "Theme", "", |ui| {
            let options = [
                (ThemeChoice::System, "Same as the system"),
                (ThemeChoice::Light, "Light"),
                (ThemeChoice::Dark, "Dark"),
            ];
            choice(ui, "theme", &mut settings.theme, &options);
        });
        setting(
            ui,
            &palette,
            "Page zoom",
            "Used by sites you have not zoomed yourself",
            |ui| {
                let levels = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];
                ComboBox::from_id_salt("zoom")
                    .width(190.0)
                    .selected_text(zoom::percent(settings.default_zoom))
                    .show_ui(ui, |ui| {
                        for level in levels {
                            ui.selectable_value(
                                &mut settings.default_zoom,
                                level,
                                zoom::percent(level),
                            );
                        }
                    });
            },
        );
        setting(ui, &palette, "Show the home button", "", |ui| {
            widgets::switch(ui, &palette, &mut settings.show_home_button);
        });
        setting(
            ui,
            &palette,
            "Always show the bookmarks bar",
            "Otherwise it only appears on the New Tab page",
            |ui| {
                widgets::switch(ui, &palette, &mut settings.show_bookmarks_bar);
            },
        );
    });

    ui.label(RichText::new("Search and startup").strong());
    card(ui, &palette, |ui| {
        setting(
            ui,
            &palette,
            "Search engine",
            "Used by the address bar",
            |ui| {
                let options = SearchEngine::ALL.map(|engine| (engine, engine.name()));
                choice(ui, "search-engine", &mut settings.search_engine, &options);
            },
        );
        setting(ui, &palette, "On startup", "", |ui| {
            let options = [
                (Startup::NewTab, "Open a new tab"),
                (Startup::ContinueSession, "Continue where I left off"),
                (Startup::HomePage, "Open the home page"),
            ];
            choice(ui, "startup", &mut settings.startup, &options);
        });
        setting(
            ui,
            &palette,
            "Home page",
            "Leave empty to use the New Tab page",
            |ui| {
                ui.add(
                    TextEdit::singleline(&mut settings.home_page)
                        .hint_text("example.com")
                        .desired_width(230.0),
                );
            },
        );
    });

    ui.label(RichText::new("Downloads").strong());
    card(ui, &palette, |ui| {
        let directory = settings
            .download_directory
            .clone()
            .unwrap_or_else(crate::platform::default_download_directory);
        setting(
            ui,
            &palette,
            "Location",
            &directory.display().to_string(),
            |ui| {
                if ui.button("Change…").clicked() {
                    commands.push(Command::ChooseDownloadDirectory);
                }
            },
        );
        setting(ui, &palette, "Ask where to save each file", "", |ui| {
            widgets::switch(ui, &palette, &mut settings.ask_where_to_save);
        });
    });

    ui.label(RichText::new("Privacy and security").strong());
    card(ui, &palette, |ui| {
        setting(
            ui,
            &palette,
            "Browsing data",
            "History, cookies and cached files",
            |ui| {
                if ui.button("Clear browsing data…").clicked() {
                    view.state.pages.clear.open = true;
                }
            },
        );
        let mut forgotten = None;
        for (site, feature, allowed) in settings.permissions() {
            let answer = if allowed { "Allowed" } else { "Blocked" };
            setting(ui, &palette, site, &format!("{feature}: {answer}"), |ui| {
                if ui.button("Forget").clicked() {
                    forgotten = Some((site.to_owned(), feature.to_owned()));
                }
            });
        }
        if let Some((site, feature)) = forgotten {
            settings.forget_permission(&site, &feature);
        }
    });

    ui.label(RichText::new("Advanced").strong());
    card(ui, &palette, |ui| {
        setting(
            ui,
            &palette,
            "Experimental web features",
            "Makes more sites work. Takes effect after a restart",
            |ui| {
                widgets::switch(ui, &palette, &mut settings.experimental_features);
            },
        );
        setting(
            ui,
            &palette,
            "Remote developer tools",
            "Lets Firefox on this computer inspect pages through about:debugging, at \
             localhost:6080. Takes effect after a restart",
            |ui| {
                widgets::switch(ui, &palette, &mut settings.devtools_server);
            },
        );
    });
    if *settings != before {
        commands.push(Command::SettingsChanged);
    }
}

fn version(ui: &mut Ui, view: &mut View<'_>) {
    let palette = view.palette;
    card(ui, &palette, |ui| {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Logo, palette.text);
            ui.add_space(8.0);
            ui.vertical(|ui| {
                ui.add_space(6.0);
                ui.label(RichText::new("Rustrome").size(20.0));
                ui.label(
                    RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                        .color(palette.muted),
                );
            });
        });
        ui.add_space(8.0);
        let media = if cfg!(feature = "media") {
            "Yes"
        } else {
            "No (built without the media feature)"
        };
        let rows = [
            ("Engine", "Servo 0.9".to_owned()),
            ("User agent", view.user_agent.to_owned()),
            ("Audio and video", media.to_owned()),
            (
                "System",
                format!("{} ({})", std::env::consts::OS, std::env::consts::ARCH),
            ),
            ("Profile", view.profile.directory().display().to_string()),
        ];
        egui::Grid::new("version")
            .num_columns(2)
            .spacing([24.0, 8.0])
            .show(ui, |ui| {
                for (name, value) in rows {
                    ui.label(RichText::new(name).color(palette.muted));
                    ui.add(egui::Label::new(value).wrap().selectable(true));
                    ui.end_row();
                }
            });
    });
}

fn clear_dialog(ui: &Ui, view: &mut View<'_>) {
    let palette = view.palette;
    let state = &mut view.state.pages.clear;
    let mut open = true;
    let frame = egui::Frame::popup(ui.style()).inner_margin(egui::Margin::same(20));
    let modal = egui::Modal::new(Id::new("clear-data"))
        .frame(frame)
        .show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            ui.label(RichText::new("Clear browsing data").size(17.0).strong());
            ui.add_space(8.0);
            ui.checkbox(&mut state.history, "Browsing history");
            ui.horizontal(|ui| {
                ui.add_space(26.0);
                ui.add_enabled_ui(state.history, |ui| {
                    ui.label("From");
                    ComboBox::from_id_salt("clear-range")
                        .selected_text(CLEAR_RANGES[state.range].0)
                        .show_ui(ui, |ui| {
                            for (index, (name, _)) in CLEAR_RANGES.iter().enumerate() {
                                ui.selectable_value(&mut state.range, index, *name);
                            }
                        });
                });
            });
            ui.checkbox(&mut state.cookies, "All cookies and site data");
            ui.checkbox(&mut state.cache, "All cached files");
            let note = "Clearing cookies signs you out of most sites.";
            ui.label(RichText::new(note).size(12.0).color(palette.muted));
            ui.add_space(12.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let any = state.history || state.cookies || state.cache;
                ui.add_enabled_ui(any, |ui| {
                    if widgets::primary_button(ui, &palette, "Clear data").clicked() {
                        view.commands.push(Command::ClearData(ClearData {
                            history: state.history.then_some(CLEAR_RANGES[state.range].1),
                            cookies: state.cookies,
                            cache: state.cache,
                        }));
                        open = false;
                    }
                });
                if ui.button("Cancel").clicked() {
                    open = false;
                }
            });
        });
    if modal.should_close() {
        open = false;
    }
    state.open = open;
}
