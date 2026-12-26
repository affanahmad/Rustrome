//! The browser's interface, drawn with egui around (and sometimes over) the page.

pub mod console;
pub mod icons;
pub mod omnibox;
pub mod pages;
pub mod tab_strip;
pub mod theme;
pub mod widgets;

use std::time::{Duration, Instant};

use egui::{
    Align2, Area, Color32, CornerRadius, FontId, Frame, Id, Key, Margin, Modifiers, Order, Panel,
    Popup, Rect, RichText, Sense, TextEdit, Ui, Vec2, pos2, vec2,
};
use rustrome_core::downloads::{DownloadState, Downloads, format_size};
use rustrome_core::internal::InternalPage;
use rustrome_core::profile::Profile;
use rustrome_core::zoom;

use self::icons::Icon;
use self::theme::Palette;
use self::widgets::{icon_button, menu_item, shortcut};
use crate::command::{Command, OpenIn};
use crate::dialogs::{self, Outcome};
use crate::tab::{Failure, Tab};

const TOOLBAR_HEIGHT: f32 = 46.0;
const BOOKMARKS_HEIGHT: f32 = 34.0;
const TOOLTIP_DELAY: Duration = Duration::from_millis(500);
const TOAST_DURATION: Duration = Duration::from_secs(5);

/// A tooltip that the page asked for. It appears once the pointer has rested for a moment.
pub struct Tooltip {
    pub id: servo::EmbedderControlId,
    pub text: String,
    pub since: Instant,
}

/// Interface state that lasts longer than one frame.
#[derive(Default)]
pub struct UiState {
    pub omnibox: omnibox::Omnibox,
    pub find: Option<FindBar>,
    pub console: Option<console::ConsolePanel>,
    pub pages: pages::PagesState,
    pub tooltip: Option<Tooltip>,
    pub fullscreen: bool,
    tab_drag: Option<tab_strip::Drag>,
    toast: Option<(String, Instant)>,
}

impl UiState {
    /// Show a short message at the bottom of the window for a moment.
    pub fn toast(&mut self, message: impl Into<String>) {
        self.toast = Some((message.into(), Instant::now()));
    }

    pub fn clear_toast(&mut self) {
        self.toast = None;
    }
}

#[derive(Default)]
pub struct FindBar {
    pub query: String,
    /// The current match and the number of matches, once the search has run.
    pub result: Option<(usize, usize)>,
    pub wants_focus: bool,
    /// The text changed since the last search.
    pub changed: bool,
}

/// What the interface shows, for the duration of one frame.
pub struct View<'a> {
    pub tabs: &'a mut Vec<Tab>,
    pub active: usize,
    pub state: &'a mut UiState,
    pub profile: &'a mut Profile,
    pub downloads: &'a Downloads,
    pub palette: Palette,
    pub can_reopen: bool,
    pub user_agent: &'a str,
    pub commands: Vec<Command>,
}

/// What the window needs to know about the frame that was just laid out.
pub struct Layout {
    /// Where the page goes, in points.
    pub content: Rect,
    /// Whether the page should be visible there.
    pub shows_web: bool,
}

impl View<'_> {
    pub fn show(&mut self, ui: &mut Ui) -> Layout {
        let palette = self.palette;
        if !self.state.fullscreen {
            Panel::top("tab-strip")
                .exact_size(tab_strip::HEIGHT)
                .frame(Frame::NONE)
                .show_separator_line(false)
                .show_inside(ui, |ui| {
                    let strip = tab_strip::Strip {
                        tabs: self.tabs,
                        active: self.active,
                        incognito: self.profile.is_incognito(),
                        can_reopen: self.can_reopen,
                        palette: &palette,
                    };
                    strip.show(ui, &mut self.state.tab_drag, &mut self.commands);
                });
            Panel::top("toolbar")
                .exact_size(TOOLBAR_HEIGHT)
                .frame(
                    Frame::new()
                        .fill(palette.toolbar)
                        .inner_margin(Margin::symmetric(8, 6)),
                )
                .show_separator_line(false)
                .show_inside(ui, |ui| self.toolbar(ui));
            let on_new_tab = self.tabs[self.active].internal_page() == Some(InternalPage::NewTab);
            if (self.profile.settings.show_bookmarks_bar || on_new_tab)
                && !self.profile.bookmarks.entries().is_empty()
            {
                Panel::top("bookmarks-bar")
                    .exact_size(BOOKMARKS_HEIGHT)
                    .frame(
                        Frame::new()
                            .fill(palette.toolbar)
                            .inner_margin(Margin::symmetric(8, 2)),
                    )
                    .show_separator_line(false)
                    .show_inside(ui, |ui| self.bookmarks_bar(ui));
            }
            let rest = ui.available_rect_before_wrap();
            let line = Rect::from_min_size(rest.min, vec2(rest.width(), 1.0));
            ui.painter().rect_filled(line, 0.0, palette.border);
            ui.add_space(1.0);
        }

        if let Some(console) = &mut self.state.console {
            let tab = &mut self.tabs[self.active];
            console.show(ui, &mut tab.console, &palette, &mut self.commands);
        }

        let content = ui.available_rect_before_wrap();
        let shows_web = self.content(ui, content);
        self.overlays(ui, content, shows_web);
        Layout { content, shows_web }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal_centered(|ui| {
            let tab = &self.tabs[self.active];
            let page_zoom = tab.webview.page_zoom();
            let mut button = |ui: &mut Ui, icon, label: &str, enabled, command| {
                if icon_button(ui, &palette, icon, label, enabled).clicked() {
                    self.commands.push(command);
                }
            };
            button(
                ui,
                Icon::Back,
                "Back",
                tab.webview.can_go_back(),
                Command::Back,
            );
            button(
                ui,
                Icon::Forward,
                "Forward",
                tab.webview.can_go_forward(),
                Command::Forward,
            );
            if tab.loading {
                button(ui, Icon::Close, "Stop loading", true, Command::Stop);
            } else {
                button(ui, Icon::Reload, "Reload", true, Command::Reload);
            }
            if self.profile.settings.show_home_button {
                button(ui, Icon::Home, "Home", true, Command::Home);
            }
            ui.add_space(4.0);

            let show_downloads = !self.downloads.items().is_empty();
            let right = if show_downloads { 76.0 } else { 40.0 };
            let width = (ui.available_width() - right).max(80.0);
            self.state.omnibox.show(
                ui,
                width,
                tab,
                self.profile,
                page_zoom,
                &palette,
                &mut self.commands,
            );
            ui.add_space(4.0);
            if show_downloads {
                self.downloads_button(ui);
            }
            let menu = icon_button(ui, &palette, Icon::Menu, "Menu", true);
            Popup::menu(&menu)
                .width(270.0)
                .show(|ui| self.main_menu(ui, page_zoom));
        });
    }

    fn main_menu(&mut self, ui: &mut Ui, page_zoom: f32) {
        ui.set_width(270.0);
        let commands = &mut self.commands;
        let mut item = |ui: &mut Ui, label: &str, keys: &str, command: Command| {
            if menu_item(ui, label, &shortcut(keys)).clicked() {
                commands.push(command);
                ui.close();
            }
        };
        item(ui, "New tab", "Ctrl+T", Command::NewTab);
        item(ui, "New window", "Ctrl+N", Command::NewWindow);
        item(
            ui,
            "New incognito window",
            "Ctrl+Shift+N",
            Command::NewIncognitoWindow,
        );
        ui.separator();
        item(
            ui,
            "History",
            "Ctrl+H",
            Command::OpenPage(InternalPage::History),
        );
        item(
            ui,
            "Downloads",
            "Ctrl+J",
            Command::OpenPage(InternalPage::Downloads),
        );
        item(
            ui,
            "Bookmarks",
            "Ctrl+Shift+O",
            Command::OpenPage(InternalPage::Bookmarks),
        );
        ui.separator();
        ui.horizontal(|ui| {
            ui.set_height(30.0);
            ui.add_space(10.0);
            ui.label("Zoom");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let full = ui.button("⛶").on_hover_text("Full screen (F11)");
                if full.clicked() {
                    commands.push(Command::ToggleFullscreen);
                    ui.close();
                }
                if ui.button("+").clicked() {
                    commands.push(Command::ZoomIn);
                }
                ui.add_sized([44.0, 20.0], egui::Label::new(zoom::percent(page_zoom)));
                if ui.button("−").clicked() {
                    commands.push(Command::ZoomOut);
                }
            });
        });
        ui.separator();
        let mut item = |ui: &mut Ui, label: &str, keys: &str, command: Command| {
            if menu_item(ui, label, &shortcut(keys)).clicked() {
                commands.push(command);
                ui.close();
            }
        };
        item(ui, "Find in page…", "Ctrl+F", Command::Find);
        item(ui, "Save a screenshot", "", Command::TakeScreenshot);
        item(ui, "View page source", "Ctrl+U", Command::ViewSource);
        item(ui, "Console", "F12", Command::ToggleConsole);
        ui.separator();
        item(
            ui,
            "Settings",
            "",
            Command::OpenPage(InternalPage::Settings),
        );
        item(
            ui,
            "About Rustrome",
            "",
            Command::OpenPage(InternalPage::Version),
        );
        item(ui, "Exit", "Ctrl+Q", Command::Quit);
    }

    fn downloads_button(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        let response = icon_button(ui, &palette, Icon::Download, "Downloads", true);
        let active: Vec<_> = self
            .downloads
            .items()
            .iter()
            .filter(|item| item.is_active())
            .collect();
        if !active.is_empty() {
            // A ring around the icon shows the progress of everything together.
            let known: Vec<f32> = active.iter().filter_map(|item| item.fraction()).collect();
            let fraction = if known.is_empty() {
                0.25
            } else {
                known.iter().sum::<f32>() / known.len() as f32
            };
            let start = -std::f32::consts::FRAC_PI_2;
            let ring = icons::arc_points(
                response.rect.center(),
                14.0,
                start,
                start + fraction.max(0.02) * std::f32::consts::TAU,
            );
            ui.painter().add(egui::Shape::line(
                ring,
                egui::Stroke::new(2.5_f32, palette.accent),
            ));
        }
        Popup::menu(&response).width(320.0).show(|ui| {
            ui.set_width(320.0);
            ui.horizontal(|ui| {
                ui.set_height(28.0);
                ui.add_space(6.0);
                ui.label(RichText::new("Recent downloads").strong());
            });
            for item in self.downloads.items().iter().rev().take(5) {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(22.0, 36.0), Sense::hover());
                    let icon = Rect::from_center_size(rect.center(), Vec2::splat(18.0));
                    icons::paint(ui.painter(), icon, Icon::Document, palette.muted);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let name = egui::Label::new(item.file_name()).truncate();
                        let is_complete = item.state == DownloadState::Complete;
                        let name = ui.add(name.sense(Sense::click()));
                        if is_complete {
                            let name = name.on_hover_cursor(egui::CursorIcon::PointingHand);
                            if name.clicked() {
                                self.commands.push(Command::OpenFile(item.path.clone()));
                                ui.close();
                            }
                        }
                        ui.label(
                            RichText::new(describe_download(item))
                                .size(12.0)
                                .color(palette.muted),
                        );
                    });
                });
            }
            ui.separator();
            if menu_item(ui, "Show all downloads", &shortcut("Ctrl+J")).clicked() {
                self.commands
                    .push(Command::OpenPage(InternalPage::Downloads));
                ui.close();
            }
        });
    }

    fn bookmarks_bar(&mut self, ui: &mut Ui) {
        let palette = self.palette;
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.horizontal_centered(|ui| {
            let mut removed = None;
            for bookmark in self.profile.bookmarks.entries() {
                let font = FontId::proportional(12.5);
                let galley = ui.painter().layout_no_wrap(
                    widgets::single_line(&widgets::elide(&bookmark.title, 24)),
                    font.clone(),
                    palette.text,
                );
                let size = vec2(galley.size().x + 38.0, 28.0);
                if ui.available_width() < size.x + 4.0 {
                    let response = icon_button(ui, &palette, Icon::Forward, "All bookmarks", true);
                    if response.clicked() {
                        self.commands
                            .push(Command::OpenPage(InternalPage::Bookmarks));
                    }
                    break;
                }
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                if response.hovered() {
                    ui.painter()
                        .rect_filled(rect, CornerRadius::same(14), palette.hover);
                }
                let icon =
                    Rect::from_center_size(rect.left_center() + vec2(16.0, 0.0), Vec2::splat(16.0));
                let open_tab = self
                    .tabs
                    .iter()
                    .find(|tab| tab.url.host() == bookmark.url.host());
                match open_tab.and_then(|tab| tab.favicon.as_ref()) {
                    Some(favicon) => {
                        widgets::favicon(ui, icon, Some(favicon), Icon::Globe, palette.muted);
                    }
                    None => widgets::site_badge(ui, icon, &bookmark.title),
                }
                let position = rect.left_center() + vec2(29.0, 0.0);
                widgets::text_in(
                    ui,
                    position,
                    size.x - 34.0,
                    &galley.job.text,
                    font,
                    palette.text,
                );

                let open = |target| Command::Open(bookmark.url.clone(), target);
                if response.middle_clicked() {
                    self.commands.push(open(OpenIn::BackgroundTab));
                } else if response.clicked() {
                    let new_tab = ui.input(|input| input.modifiers.command);
                    self.commands.push(open(if new_tab {
                        OpenIn::BackgroundTab
                    } else {
                        OpenIn::CurrentTab
                    }));
                }
                response.context_menu(|ui| {
                    ui.set_width(200.0);
                    if menu_item(ui, "Open in new tab", "").clicked() {
                        self.commands.push(open(OpenIn::BackgroundTab));
                        ui.close();
                    }
                    if menu_item(ui, "Open in new window", "").clicked() {
                        self.commands.push(open(OpenIn::NewWindow));
                        ui.close();
                    }
                    ui.separator();
                    if menu_item(ui, "Manage bookmarks", &shortcut("Ctrl+Shift+O")).clicked() {
                        self.commands
                            .push(Command::OpenPage(InternalPage::Bookmarks));
                        ui.close();
                    }
                    if !self.profile.is_incognito() && menu_item(ui, "Remove", "").clicked() {
                        removed = Some(bookmark.id);
                        ui.close();
                    }
                });
                response.on_hover_text(format!(
                    "{}\n{}",
                    bookmark.title,
                    widgets::elide(bookmark.url.as_str(), 100)
                ));
            }
            if let Some(id) = removed {
                self.profile.bookmarks.remove(id);
                self.commands.push(Command::BookmarksChanged);
            }
        });
    }

    /// Fill the page area. Returns whether that is left to the web page itself.
    fn content(&mut self, ui: &mut Ui, content: Rect) -> bool {
        let tab = &self.tabs[self.active];
        let host = tab.url.host_str().unwrap_or("The site");
        let error = if let Some(reason) = &tab.crashed {
            Some(ErrorPage {
                title: "Aw, snap!",
                text: "Something went wrong while showing this page.".into(),
                detail: reason,
                action: ("Reload", Command::Reload),
            })
        } else {
            tab.failure.as_ref().map(|failure| match failure {
                Failure::Network(reason) => ErrorPage {
                    title: "This site can’t be reached",
                    text: format!("{host} did not respond. Check the address and your connection."),
                    detail: reason,
                    action: ("Reload", Command::Reload),
                },
                Failure::Certificate => ErrorPage {
                    title: "Your connection is not private",
                    text: format!(
                        "{host} could not prove who it is. Someone could be pretending to be this \
                         site to steal your passwords or messages."
                    ),
                    detail: "The site’s certificate is not trusted, has expired, or is for another site.",
                    action: ("Go back", Command::LeaveSite),
                },
            })
        };
        if let Some(error) = error {
            error.show(ui, content, &self.palette, &mut self.commands);
            return false;
        }
        let Some(page) = tab.internal_page() else {
            return true;
        };
        ui.painter().rect_filled(content, 0.0, self.palette.page);
        pages::show(ui, content, page, self);
        false
    }

    fn overlays(&mut self, ui: &mut Ui, content: Rect, shows_web: bool) {
        let context = ui.ctx().clone();
        let palette = self.palette;
        if let Some(find) = &mut self.state.find {
            find_bar(&context, content, find, &palette, &mut self.commands);
        }

        let tab = &mut self.tabs[self.active];
        if !tab.dialogs.is_empty() {
            let mut slot = tab.dialogs.pop_front();
            let outcome = dialogs::show(
                &context,
                &mut slot,
                &tab.url,
                content,
                context.pixels_per_point(),
                &palette,
                &mut self.commands,
            );
            if let Some(dialog) = slot {
                tab.dialogs.push_front(dialog);
            } else {
                context.request_repaint();
            }
            if let Outcome::Permission {
                site,
                feature,
                allowed,
            } = outcome
            {
                self.profile
                    .settings
                    .set_permission(&site, feature, allowed);
                self.commands.push(Command::SettingsChanged);
            }
        }

        if shows_web && let Some(status) = tab.webview.status_text() {
            status_bubble(&context, content, &status, &palette);
        }
        if shows_web && let Some(tooltip) = &self.state.tooltip {
            let remaining = TOOLTIP_DELAY.saturating_sub(tooltip.since.elapsed());
            if remaining.is_zero() {
                let id = Id::new("page-tooltip");
                let layer = egui::LayerId::new(Order::Tooltip, id);
                egui::Tooltip::always_open(context.clone(), layer, id, content)
                    .at_pointer()
                    .show(|ui| {
                        ui.set_max_width(320.0);
                        ui.label(widgets::elide(&tooltip.text, 600));
                    });
            } else {
                context.request_repaint_after(remaining);
            }
        }
        if let Some((message, shown_at)) = &self.state.toast {
            let remaining = TOAST_DURATION.saturating_sub(shown_at.elapsed());
            if remaining.is_zero() {
                self.state.toast = None;
            } else {
                toast(&context, content, message);
                context.request_repaint_after(remaining);
            }
        }
    }
}

pub fn describe_download(item: &rustrome_core::downloads::Download) -> String {
    match &item.state {
        DownloadState::Complete => format!("{} • Done", format_size(item.received)),
        DownloadState::Cancelled => "Cancelled".into(),
        DownloadState::Failed(reason) => format!("Failed: {reason}"),
        DownloadState::InProgress => {
            let mut text = format_size(item.received);
            if let Some(total) = item.total {
                text = format!("{text} of {}", format_size(total));
            }
            if item.speed > 0.0 {
                text = format!("{text} • {}/s", format_size(item.speed as u64));
            }
            text
        }
    }
}

fn find_bar(
    context: &egui::Context,
    content: Rect,
    find: &mut FindBar,
    palette: &Palette,
    commands: &mut Vec<Command>,
) {
    Area::new(Id::new("find-bar"))
        .order(Order::Foreground)
        .pivot(Align2::RIGHT_TOP)
        .fixed_pos(content.right_top() + vec2(-20.0, 4.0))
        .show(context, |ui| {
            Frame::popup(ui.style())
                .inner_margin(Margin::symmetric(12, 6))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.horizontal(|ui| {
                        let id = Id::new("find-field");
                        if ui.memory(|memory| memory.has_focus(id)) {
                            let (next, previous, escape) = ui.input_mut(|input| {
                                (
                                    input.consume_key(Modifiers::NONE, Key::Enter),
                                    input.consume_key(Modifiers::SHIFT, Key::Enter),
                                    input.consume_key(Modifiers::NONE, Key::Escape),
                                )
                            });
                            if next {
                                commands.push(Command::FindNext);
                            } else if previous {
                                commands.push(Command::FindPrevious);
                            } else if escape {
                                commands.push(Command::CloseFind);
                            }
                        }
                        let field = ui.add(
                            TextEdit::singleline(&mut find.query)
                                .id(id)
                                .frame(Frame::NONE)
                                .hint_text("Find in page")
                                .desired_width(200.0),
                        );
                        widgets::keep_escape(ui, id);
                        if std::mem::take(&mut find.wants_focus) {
                            field.request_focus();
                        }
                        if field.changed() {
                            find.changed = true;
                        }
                        let (text, color) = match find.result {
                            _ if find.query.is_empty() => (String::new(), palette.muted),
                            Some((_, 0)) => ("0/0".into(), palette.danger),
                            Some((current, count)) => (format!("{current}/{count}"), palette.muted),
                            None => (String::new(), palette.muted),
                        };
                        let label = egui::Label::new(RichText::new(text).size(12.5).color(color));
                        ui.add_sized([58.0, 20.0], label);
                        ui.separator();
                        let mut button = |ui: &mut Ui, icon, label: &str, command| {
                            let response = widgets::sized_icon_button(
                                ui, palette, icon, label, true, 26.0, 15.0,
                            );
                            if response.clicked() {
                                commands.push(command);
                            }
                        };
                        button(ui, Icon::Up, "Previous", Command::FindPrevious);
                        button(ui, Icon::Down, "Next", Command::FindNext);
                        button(ui, Icon::Close, "Close find bar", Command::CloseFind);
                    });
                });
        });
}

/// The address of the link under the pointer, in the bottom corner.
fn status_bubble(context: &egui::Context, content: Rect, status: &str, palette: &Palette) {
    let painter = context.layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("status")));
    let font = FontId::proportional(12.0);
    let mut job =
        egui::text::LayoutJob::simple_singleline(widgets::single_line(status), font, palette.text);
    job.wrap = egui::text::TextWrapping::truncate_at_width(content.width() * 0.6);
    let galley = painter.layout_job(job);
    let size = galley.size() + vec2(16.0, 8.0);
    let mut rect = Rect::from_min_size(content.left_bottom() - vec2(0.0, size.y), size);
    // Get out of the way when the pointer is there, so that nothing on the page is covered.
    if context
        .input(|input| input.pointer.hover_pos())
        .is_some_and(|pointer| rect.expand(12.0).contains(pointer))
    {
        rect = Rect::from_min_size(pos2(content.right() - size.x, rect.top()), size);
    }
    painter.rect_filled(rect, CornerRadius::same(4), palette.toolbar);
    painter.rect_stroke(
        rect,
        CornerRadius::same(4),
        (1.0, palette.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(rect.min + vec2(8.0, 4.0), galley, palette.text);
}

fn toast(context: &egui::Context, content: Rect, message: &str) {
    let painter = context.layer_painter(egui::LayerId::new(Order::Tooltip, Id::new("toast")));
    let font = FontId::proportional(13.5);
    let mut job = egui::text::LayoutJob::simple_singleline(
        widgets::single_line(message),
        font,
        Color32::WHITE,
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width((content.width() - 80.0).min(640.0));
    let galley = painter.layout_job(job);
    let size = galley.size() + vec2(32.0, 20.0);
    let rect = Align2::CENTER_BOTTOM.anchor_size(content.center_bottom() - vec2(0.0, 24.0), size);
    painter.rect_filled(
        rect,
        CornerRadius::same(8),
        Color32::from_rgb(0x30, 0x31, 0x34),
    );
    painter.galley(rect.min + vec2(16.0, 10.0), galley, Color32::WHITE);
}

/// What to show in place of a page that crashed or never arrived.
struct ErrorPage<'a> {
    title: &'a str,
    text: String,
    detail: &'a str,
    action: (&'a str, Command),
}

impl ErrorPage<'_> {
    fn show(self, ui: &mut Ui, content: Rect, palette: &Palette, commands: &mut Vec<Command>) {
        ui.painter().rect_filled(content, 0.0, palette.page);
        let area =
            Rect::from_center_size(content.center(), vec2(content.width().min(480.0), 260.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(area), |ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            icons::paint(ui.painter(), rect, Icon::Warning, palette.muted);
            ui.add_space(12.0);
            ui.label(RichText::new(self.title).size(24.0));
            ui.label(self.text);
            let detail = widgets::elide(self.detail, 300);
            ui.label(RichText::new(detail).size(12.0).color(palette.muted));
            ui.add_space(12.0);
            let (label, command) = self.action;
            if widgets::primary_button(ui, palette, label).clicked() {
                commands.push(command);
            }
        });
    }
}
