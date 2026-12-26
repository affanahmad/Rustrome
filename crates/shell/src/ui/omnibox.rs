//! The combined address and search bar.

use egui::text::{CCursor, CCursorRange};
use egui::{
    Align2, Area, Color32, CornerRadius, FontId, Frame, Id, Key, Margin, Modifiers, Order, Rect,
    Sense, Stroke, StrokeKind, TextEdit, Ui, Vec2, pos2, vec2,
};
use rustrome_core::internal::InternalPage;
use rustrome_core::omnibox::{self, Suggestion, SuggestionKind};
use rustrome_core::profile::Profile;
use rustrome_core::site::{self, Security};
use rustrome_core::zoom;

use super::icons::{self, Icon};
use super::theme::Palette;
use super::widgets;
use crate::command::{Command, OpenIn};
use crate::tab::{Failure, Tab};

const HEIGHT: f32 = 34.0;
const MAX_SUGGESTIONS: usize = 8;
const ROW_HEIGHT: f32 = 36.0;

#[derive(Default)]
pub struct Omnibox {
    text: String,
    /// What the user typed, which comes back when they leave the list of suggestions.
    typed: String,
    editing: bool,
    suggestions: Vec<Suggestion>,
    selected: Option<usize>,
    wants_focus: bool,
    /// A suggestion is being clicked. The text field loses its focus before the click is
    /// complete, and the list must not vanish in between.
    pressing: bool,
}

impl Omnibox {
    fn id() -> Id {
        Id::new("omnibox")
    }

    pub fn focus(&mut self) {
        self.wants_focus = true;
    }

    pub fn is_open(&self) -> bool {
        self.editing || self.pressing
    }

    /// Throw away what was typed, for instance because another tab was selected.
    pub fn reset(&mut self) {
        *self = Self {
            wants_focus: self.wants_focus,
            ..Self::default()
        };
    }

    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        width: f32,
        tab: &Tab,
        profile: &Profile,
        page_zoom: f32,
        palette: &Palette,
        commands: &mut Vec<Command>,
    ) {
        let (rect, background) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
        // What goes inside is placed by hand, and must not affect the rest of the toolbar.
        let ui = &mut ui.new_child(egui::UiBuilder::new().max_rect(rect));
        let has_focus = ui.memory(|memory| memory.has_focus(Self::id()));
        let is_new_tab = tab.internal_page() == Some(InternalPage::NewTab);

        let fill = if has_focus {
            palette.card
        } else if background.hovered() {
            palette.field.blend(palette.hover)
        } else {
            palette.field
        };
        ui.painter().rect_filled(rect, CornerRadius::same(17), fill);
        if has_focus {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(17),
                Stroke::new(2.0_f32, palette.accent),
                StrokeKind::Inside,
            );
        }

        let text_left = self.show_site_info(ui, rect, tab, has_focus, palette);
        let text_right = show_actions(ui, rect, tab, profile, page_zoom, palette, commands);

        if has_focus {
            self.handle_keys(ui, tab, commands);
        } else if !self.pressing {
            self.editing = false;
            self.text = if is_new_tab {
                String::new()
            } else {
                site::display_url(&tab.url)
            };
        }

        let field = Rect::from_min_max(
            pos2(text_left, rect.top()),
            pos2(text_right.max(text_left + 10.0), rect.bottom()),
        );
        let hint = format!(
            "Search {} or type a URL",
            profile.settings.search_engine.name()
        );
        let edit = TextEdit::singleline(&mut self.text)
            .id(Self::id())
            .font(FontId::proportional(14.0))
            .frame(Frame::NONE)
            .hint_text(egui::RichText::new(hint).color(palette.muted))
            .margin(Margin::ZERO)
            .vertical_align(egui::Align::Center)
            .text_color(palette.text)
            .desired_width(field.width());
        let response = ui.put(field, edit);
        widgets::keep_escape(ui, Self::id());

        if self.wants_focus || background.clicked() {
            self.wants_focus = false;
            response.request_focus();
        }
        if response.gained_focus() || (response.has_focus() && !self.editing) {
            self.begin_editing(ui, tab, is_new_tab);
        }
        if response.changed() {
            self.typed = self.text.clone();
            self.selected = None;
            self.suggestions = omnibox::suggest(
                &self.typed,
                profile.settings.search_engine,
                &profile.bookmarks,
                &profile.history,
                MAX_SUGGESTIONS,
            );
        }
        if self.is_open() && !self.suggestions.is_empty() {
            self.show_suggestions(ui, rect, palette, commands);
        } else {
            self.pressing = false;
        }
    }

    /// Show the full address, and select all of it, so that typing replaces it.
    fn begin_editing(&mut self, ui: &Ui, tab: &Tab, is_new_tab: bool) {
        self.editing = true;
        self.text = if is_new_tab {
            String::new()
        } else {
            tab.url.to_string()
        };
        self.typed = self.text.clone();
        self.suggestions.clear();
        self.selected = None;
        let mut state =
            egui::text_edit::TextEditState::load(ui.ctx(), Self::id()).unwrap_or_default();
        let end = CCursor::new(self.text.chars().count());
        state
            .cursor
            .set_char_range(Some(CCursorRange::two(CCursor::new(0), end)));
        state.store(ui.ctx(), Self::id());
        ui.ctx().request_repaint();
    }

    /// Handle keys before the text field gets to see them.
    fn handle_keys(&mut self, ui: &mut Ui, tab: &Tab, commands: &mut Vec<Command>) {
        let (down, up, escape, enter, enter_in_new_tab) = ui.input_mut(|input| {
            (
                input.consume_key(Modifiers::NONE, Key::ArrowDown),
                input.consume_key(Modifiers::NONE, Key::ArrowUp),
                input.consume_key(Modifiers::NONE, Key::Escape),
                input.consume_key(Modifiers::NONE, Key::Enter),
                input.consume_key(Modifiers::ALT, Key::Enter),
            )
        });
        let count = self.suggestions.len();
        if (down || up) && count > 0 {
            self.selected = match (self.selected, down) {
                (None, true) => Some(1 % count),
                (None, false) => Some(count - 1),
                (Some(index), true) => Some((index + 1) % count),
                (Some(index), false) => Some((index + count - 1) % count),
            };
            self.text = match self.selected.map(|index| &self.suggestions[index]) {
                // The first entry stands for what was typed.
                Some(_) if self.selected == Some(0) => self.typed.clone(),
                Some(entry) if entry.kind == SuggestionKind::Search => entry.title.clone(),
                Some(entry) => entry.url.to_string(),
                None => self.typed.clone(),
            };
            let end = CCursor::new(self.text.chars().count());
            if let Some(mut state) = egui::text_edit::TextEditState::load(ui.ctx(), Self::id()) {
                state.cursor.set_char_range(Some(CCursorRange::one(end)));
                state.store(ui.ctx(), Self::id());
            }
        }
        if escape {
            // As in Chrome, the first press closes the list and the second one leaves.
            if self.suggestions.is_empty() {
                self.leave(ui);
            } else {
                self.text = tab.url.to_string();
                self.typed = self.text.clone();
                self.suggestions.clear();
                self.selected = None;
            }
        }
        if enter || enter_in_new_tab {
            let target = if enter_in_new_tab {
                OpenIn::NewTab
            } else {
                OpenIn::CurrentTab
            };
            let url = match self.selected {
                Some(index) => self.suggestions.get(index).map(|entry| entry.url.clone()),
                None => self.suggestions.first().map(|entry| entry.url.clone()),
            }
            // Enter without any changes loads the same address again.
            .or_else(|| (self.text == tab.url.as_str()).then(|| tab.url.clone()));
            if let Some(url) = url {
                commands.push(Command::OpenTyped(url, target));
                self.leave(ui);
            }
        }
    }

    fn leave(&mut self, ui: &Ui) {
        self.reset();
        ui.memory_mut(|memory| memory.surrender_focus(Self::id()));
    }

    fn show_site_info(
        &self,
        ui: &mut Ui,
        rect: Rect,
        tab: &Tab,
        has_focus: bool,
        palette: &Palette,
    ) -> f32 {
        let icon_rect =
            Rect::from_center_size(rect.left_center() + vec2(19.0, 0.0), Vec2::splat(15.0));
        if has_focus || tab.internal_page() == Some(InternalPage::NewTab) {
            icons::paint(ui.painter(), icon_rect, Icon::Search, palette.muted);
            return rect.left() + 36.0;
        }
        let security = Security::of(&tab.url);
        let (icon, label, color, explanation) = match security {
            _ if matches!(tab.failure, Some(Failure::Certificate)) => (
                Icon::Warning,
                "Not secure",
                palette.danger,
                "This site could not prove who it is. Someone could be pretending to be the site \
                 to steal passwords or other private information.",
            ),
            _ if tab.failure.is_some() => (
                Icon::Info,
                "",
                palette.muted,
                "This page could not be loaded.",
            ),
            Security::Secure => (
                Icon::Lock,
                "",
                palette.muted,
                "Your connection to this site is encrypted.",
            ),
            Security::NotSecure => (
                Icon::Warning,
                "Not secure",
                palette.danger,
                "Your connection to this site is not encrypted. Do not enter passwords or other \
                 private information, because someone on the network could read them.",
            ),
            Security::Local => (
                Icon::Document,
                "",
                palette.muted,
                "This page is on your own computer.",
            ),
            Security::Internal => (
                Icon::Logo,
                "Rustrome",
                palette.muted,
                "This page is part of Rustrome.",
            ),
            Security::Neutral => (Icon::Info, "", palette.muted, "This page is not a website."),
        };
        icons::paint(ui.painter(), icon_rect, icon, color);
        let mut left = rect.left() + 34.0;
        if !label.is_empty() {
            let text = widgets::text_in(
                ui,
                pos2(left, rect.center().y),
                100.0,
                label,
                FontId::proportional(13.0),
                color,
            );
            let x = text.right() + 8.0;
            ui.painter().vline(
                x,
                rect.center().y - 7.0..=rect.center().y + 7.0,
                (1.0, palette.border),
            );
            left = x + 8.0;
        }
        let hover = Rect::from_min_max(rect.min, pos2(left - 4.0, rect.bottom()));
        ui.interact(hover, Id::new("site-info"), Sense::hover())
            .on_hover_ui(|ui| {
                ui.set_max_width(280.0);
                ui.label(explanation);
            });
        left
    }

    fn show_suggestions(
        &mut self,
        ui: &Ui,
        field: Rect,
        palette: &Palette,
        commands: &mut Vec<Command>,
    ) {
        let list = Rect::from_min_size(
            field.left_bottom() + vec2(0.0, 4.0),
            vec2(
                field.width(),
                self.suggestions.len() as f32 * ROW_HEIGHT + 12.0,
            ),
        );
        let mut chosen = None;
        Area::new(Id::new("suggestions"))
            .order(Order::Foreground)
            .fixed_pos(list.min)
            .show(ui.ctx(), |ui| {
                let (rect, _) = ui.allocate_exact_size(list.size(), Sense::click());
                let shadow = egui::epaint::Shadow {
                    offset: [0, 4],
                    blur: 16,
                    spread: 0,
                    color: Color32::from_black_alpha(60),
                };
                ui.painter()
                    .add(shadow.as_shape(rect, CornerRadius::same(14)));
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(14), palette.card);
                for (index, entry) in self.suggestions.iter().enumerate() {
                    let row = Rect::from_min_size(
                        rect.min + vec2(0.0, 6.0 + index as f32 * ROW_HEIGHT),
                        vec2(rect.width(), ROW_HEIGHT),
                    );
                    let response = ui.interact(row, Id::new(("suggestion", index)), Sense::click());
                    let is_selected = self.selected.unwrap_or(0) == index;
                    if is_selected || response.hovered() {
                        let fill = if is_selected {
                            palette.pressed
                        } else {
                            palette.hover
                        };
                        ui.painter().rect_filled(row, 0.0, fill);
                    }
                    paint_suggestion(ui, row, entry, palette);
                    if response.clicked() || response.middle_clicked() {
                        let modifiers = ui.input(|input| input.modifiers);
                        let target = if response.middle_clicked() || modifiers.command {
                            OpenIn::NewTab
                        } else {
                            OpenIn::CurrentTab
                        };
                        chosen = Some((entry.url.clone(), target));
                    }
                }
            });
        let (pointer, pressed, down) = ui.input(|input| {
            (
                input.pointer.interact_pos(),
                input.pointer.any_pressed(),
                input.pointer.any_down(),
            )
        });
        if pressed {
            self.pressing = pointer.is_some_and(|pointer| list.contains(pointer));
        } else if !down {
            self.pressing = false;
        }
        if let Some((url, target)) = chosen {
            commands.push(Command::OpenTyped(url, target));
            self.leave(ui);
        }
    }
}

fn paint_suggestion(ui: &Ui, row: Rect, entry: &Suggestion, palette: &Palette) {
    let icon = match entry.kind {
        SuggestionKind::Navigate => Icon::Globe,
        SuggestionKind::Search => Icon::Search,
        SuggestionKind::Bookmark => Icon::Star,
        SuggestionKind::History => Icon::Clock,
    };
    let icon_rect = Rect::from_center_size(row.left_center() + vec2(20.0, 0.0), Vec2::splat(16.0));
    icons::paint(ui.painter(), icon_rect, icon, palette.muted);
    let start = row.left_center() + vec2(40.0, 0.0);
    let room = row.width() - 56.0;
    let title_room = if entry.detail.is_empty() {
        room
    } else {
        room * 0.6
    };
    let font = FontId::proportional(14.0);
    let title = widgets::text_in(ui, start, title_room, &entry.title, font, palette.text);
    if !entry.detail.is_empty() && entry.detail != entry.title {
        let color = if entry.kind == SuggestionKind::Search {
            palette.muted
        } else {
            palette.accent
        };
        let detail = format!("–  {}", entry.detail);
        let start = pos2(title.right() + 8.0, row.center().y);
        widgets::text_in(
            ui,
            start,
            row.right() - 16.0 - start.x,
            &detail,
            FontId::proportional(13.0),
            color,
        );
    }
}

/// The bookmark star and zoom level at the right end. Returns where they begin.
fn show_actions(
    ui: &mut Ui,
    rect: Rect,
    tab: &Tab,
    profile: &Profile,
    page_zoom: f32,
    palette: &Palette,
    commands: &mut Vec<Command>,
) -> f32 {
    let mut right = rect.right() - 6.0;
    if tab.internal_page().is_some() {
        return right;
    }
    // Incognito windows see bookmarks but cannot change them, so they get no star.
    if !profile.is_incognito() {
        let bookmarked = profile.bookmarks.contains(&tab.url);
        let button = Rect::from_center_size(pos2(right - 13.0, rect.center().y), Vec2::splat(26.0));
        let response = ui.interact(button, Id::new("bookmark-star"), Sense::click());
        let (icon, label) = if bookmarked {
            (Icon::StarFilled, "Remove this bookmark")
        } else {
            (Icon::Star, "Bookmark this page")
        };
        widgets::paint_icon_button(ui, palette, button, &response, icon, true, 17.0);
        if bookmarked {
            let area = Rect::from_center_size(button.center(), Vec2::splat(17.0));
            icons::paint(ui.painter(), area, icon, palette.accent);
        }
        if response.on_hover_text(label).clicked() {
            commands.push(Command::ToggleBookmark);
        }
        right = button.left() - 2.0;
    }
    if !zoom::is_default(page_zoom) {
        let button = Rect::from_center_size(pos2(right - 24.0, rect.center().y), vec2(46.0, 24.0));
        let response = ui.interact(button, Id::new("zoom-level"), Sense::click());
        let fill = if response.hovered() {
            palette.pressed
        } else {
            palette.hover
        };
        ui.painter()
            .rect_filled(button, CornerRadius::same(12), fill);
        ui.painter().text(
            button.center(),
            Align2::CENTER_CENTER,
            zoom::percent(page_zoom),
            FontId::proportional(12.0),
            palette.text,
        );
        if response.on_hover_text("Reset zoom").clicked() {
            commands.push(Command::ZoomReset);
        }
        right = button.left() - 2.0;
    }
    right
}
