//! The row of tabs at the top of the window.

use egui::{
    CornerRadius, CursorIcon, FontId, Id, Rect, Sense, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};
use rustrome_core::internal::InternalPage;
use servo::WebViewId;

use super::icons::{self, Icon};
use super::theme::Palette;
use super::widgets::{self, menu_item, shortcut};
use crate::command::Command;
use crate::tab::Tab;

pub const HEIGHT: f32 = 42.0;
const TOP: f32 = 7.0;
const MAX_WIDTH: f32 = 236.0;
const MIN_WIDTH: f32 = 40.0;
const PINNED_WIDTH: f32 = 44.0;
const NEW_TAB_WIDTH: f32 = 36.0;

/// A tab being dragged, and where in the tab the pointer grabbed it.
#[derive(Clone, Copy)]
pub struct Drag {
    tab: WebViewId,
    grab: f32,
}

pub struct Strip<'a> {
    pub tabs: &'a [Tab],
    pub active: usize,
    pub incognito: bool,
    pub can_reopen: bool,
    pub palette: &'a Palette,
}

impl Strip<'_> {
    pub fn show(&self, ui: &mut Ui, drag: &mut Option<Drag>, commands: &mut Vec<Command>) {
        let strip = ui.max_rect();
        ui.painter().rect_filled(strip, 0.0, self.palette.strip);
        let badge_width = if self.incognito { 112.0 } else { 0.0 };
        let left = strip.left() + 8.0;
        let room = strip.width() - 8.0 - NEW_TAB_WIDTH - badge_width - 8.0;
        let slots = layout(self.tabs, left, room);

        self.follow_drag(ui, &slots, drag, commands);

        // The dragged tab goes last, so that it is painted over the others.
        let dragged = drag.and_then(|drag| self.tabs.iter().position(|tab| tab.id() == drag.tab));
        for index in (0..self.tabs.len()).filter(|index| Some(*index) != dragged) {
            let (x, width) = slots[index];
            self.show_tab(ui, index, x, width, drag, commands);
        }
        if let (Some(index), Some(drag_state)) = (dragged, *drag) {
            let (_, width) = slots[index];
            let end = slots.last().map_or(left, |(x, width)| x + width);
            let pointer = ui.input(|input| input.pointer.interact_pos());
            let x = pointer.map_or(slots[index].0, |pointer| pointer.x - drag_state.grab);
            self.show_tab(
                ui,
                index,
                x.clamp(left, (end - width).max(left)),
                width,
                drag,
                commands,
            );
        }

        let end = slots.last().map_or(left, |(x, width)| x + width);
        let button = Rect::from_center_size(
            pos2(
                end + NEW_TAB_WIDTH / 2.0,
                strip.top() + (HEIGHT + TOP) / 2.0 - 1.0,
            ),
            Vec2::splat(28.0),
        );
        let response = ui.interact(button, Id::new("new-tab"), Sense::click());
        widgets::paint_icon_button(ui, self.palette, button, &response, Icon::Plus, true, 16.0);
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "New tab"));
        let label = format!("New tab ({})", shortcut("Ctrl+T"));
        if response.on_hover_text(label).clicked() {
            commands.push(Command::NewTab);
        }

        if self.incognito {
            let badge = Rect::from_min_max(
                pos2(strip.right() - badge_width, strip.top() + 8.0),
                pos2(strip.right() - 10.0, strip.bottom() - 6.0),
            );
            ui.painter()
                .rect_filled(badge, CornerRadius::same(14), self.palette.toolbar);
            let icon =
                Rect::from_center_size(badge.left_center() + vec2(17.0, 0.0), Vec2::splat(17.0));
            icons::paint(ui.painter(), icon, Icon::Incognito, self.palette.text);
            let font = FontId::proportional(12.5);
            widgets::text_in(
                ui,
                badge.left_center() + vec2(31.0, 0.0),
                70.0,
                "Incognito",
                font,
                self.palette.text,
            );
        }
    }

    /// Swap the dragged tab with a neighbour once it is more than half way past it.
    fn follow_drag(
        &self,
        ui: &Ui,
        slots: &[(f32, f32)],
        drag: &mut Option<Drag>,
        commands: &mut Vec<Command>,
    ) {
        let Some(current) = *drag else { return };
        let position = self.tabs.iter().position(|tab| tab.id() == current.tab);
        let (Some(index), true) = (position, ui.input(|input| input.pointer.primary_down())) else {
            *drag = None;
            return;
        };
        let Some(pointer) = ui.input(|input| input.pointer.interact_pos()) else {
            return;
        };
        let center = pointer.x - current.grab + slots[index].1 / 2.0;
        // Pinned tabs always stay in front of the others.
        let is_same_group = |other: usize| self.tabs[other].pinned == self.tabs[index].pinned;
        let target = slots
            .iter()
            .position(|(x, width)| center < x + width)
            .unwrap_or(slots.len() - 1);
        if target != index && is_same_group(target) {
            commands.push(Command::MoveTab(current.tab, target));
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    }

    fn show_tab(
        &self,
        ui: &mut Ui,
        index: usize,
        x: f32,
        width: f32,
        drag: &mut Option<Drag>,
        commands: &mut Vec<Command>,
    ) {
        let tab = &self.tabs[index];
        let palette = self.palette;
        let id = tab.id();
        let is_active = index == self.active;
        let strip = ui.max_rect();
        let rect = Rect::from_min_max(pos2(x, strip.top() + TOP), pos2(x + width, strip.bottom()));
        let response = ui.interact(rect, Id::new(("tab", id)), Sense::click_and_drag());
        let title = tab.display_title();
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, is_active, &title)
        });

        if is_active {
            paint_active_background(ui, rect, palette);
        } else if response.hovered() {
            let inner = rect.shrink2(vec2(2.0, 0.0)).with_max_y(rect.bottom() - 4.0);
            ui.painter()
                .rect_filled(inner, CornerRadius::same(9), palette.hover);
        } else if index + 1 != self.active && index + 1 < self.tabs.len() {
            let line = [
                pos2(rect.right(), rect.top() + 9.0),
                pos2(rect.right(), rect.bottom() - 13.0),
            ];
            ui.painter()
                .line_segment(line, (1.0, palette.muted.gamma_multiply(0.35)));
        }

        let middle = rect.center().y - 2.0;
        let compact = tab.pinned || width < 72.0;
        let show_close =
            !tab.pinned && (is_active || (!compact && (response.hovered() || width > 110.0)));
        let icon_x = if compact && !show_close || tab.pinned {
            rect.center().x
        } else {
            rect.left() + 19.0
        };
        let icon_rect = Rect::from_center_size(pos2(icon_x, middle), Vec2::splat(16.0));
        if !(compact && show_close) {
            if tab.loading {
                widgets::spinner(ui, icon_rect, palette.accent);
            } else {
                let fallback = page_icon(tab);
                widgets::favicon(ui, icon_rect, tab.favicon.as_ref(), fallback, palette.muted);
            }
        }
        if !compact {
            let right = if show_close { 30.0 } else { 10.0 };
            let start = pos2(rect.left() + 34.0, middle);
            let font = FontId::proportional(12.5);
            let color = if is_active {
                palette.text
            } else {
                palette.text.gamma_multiply(0.85)
            };
            widgets::text_in(
                ui,
                start,
                rect.right() - right - start.x,
                &title,
                font,
                color,
            );
        }

        let mut close = false;
        if show_close {
            let center = if compact {
                pos2(rect.center().x, middle)
            } else {
                pos2(rect.right() - 17.0, middle)
            };
            let button = Rect::from_center_size(center, Vec2::splat(20.0));
            let response = ui.interact(button, Id::new(("close-tab", id)), Sense::click());
            widgets::paint_icon_button(ui, palette, button, &response, Icon::Close, true, 13.0);
            response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Close tab"));
            close = response.clicked();
        }

        if close || response.middle_clicked() {
            commands.push(Command::CloseTab(id));
        } else if response.is_pointer_button_down_on()
            && ui.input(|input| input.pointer.primary_pressed())
            && !is_active
        {
            // Chrome switches on press rather than on release, which feels faster.
            commands.push(Command::ActivateTab(id));
        }
        if response.drag_started_by(egui::PointerButton::Primary)
            && let Some(origin) = ui.input(|input| input.pointer.press_origin())
        {
            *drag = Some(Drag {
                tab: id,
                grab: origin.x - rect.left(),
            });
        }
        response.context_menu(|ui| self.context_menu(ui, index, commands));
        if drag.is_none() {
            response.on_hover_ui(|ui| {
                ui.set_max_width(320.0);
                ui.label(egui::RichText::new(widgets::elide(&title, 160)).strong());
                if tab.internal_page().is_none() {
                    let address = rustrome_core::site::display_url(&tab.url);
                    let host = address.split('/').next().unwrap_or_default().to_owned();
                    ui.label(egui::RichText::new(widgets::elide(&host, 80)).color(palette.muted));
                }
            });
        }
    }

    fn context_menu(&self, ui: &mut Ui, index: usize, commands: &mut Vec<Command>) {
        ui.set_width(220.0);
        let tab = &self.tabs[index];
        let id = tab.id();
        let mut item = |ui: &mut Ui, enabled: bool, label: &str, keys: &str, command: Command| {
            ui.add_enabled_ui(enabled, |ui| {
                if menu_item(ui, label, &shortcut(keys)).clicked() {
                    commands.push(command);
                    ui.close();
                }
            });
        };
        item(ui, true, "New tab", "Ctrl+T", Command::NewTab);
        ui.separator();
        item(ui, true, "Reload", "Ctrl+R", Command::ReloadTab(id));
        item(ui, true, "Duplicate", "", Command::DuplicateTab(id));
        let pin = if tab.pinned { "Unpin" } else { "Pin" };
        item(ui, true, pin, "", Command::TogglePin(id));
        ui.separator();
        item(ui, true, "Close", "Ctrl+W", Command::CloseTab(id));
        let others = self.tabs.len() > 1;
        item(
            ui,
            others,
            "Close other tabs",
            "",
            Command::CloseOtherTabs(id),
        );
        let more = index + 1 < self.tabs.len();
        item(
            ui,
            more,
            "Close tabs to the right",
            "",
            Command::CloseTabsToRight(id),
        );
        ui.separator();
        item(
            ui,
            self.can_reopen,
            "Reopen closed tab",
            "Ctrl+Shift+T",
            Command::ReopenClosedTab,
        );
    }
}

fn page_icon(tab: &Tab) -> Icon {
    match tab.internal_page() {
        Some(InternalPage::NewTab | InternalPage::Version) => Icon::Logo,
        Some(InternalPage::History) => Icon::Clock,
        Some(InternalPage::Bookmarks) => Icon::StarFilled,
        Some(InternalPage::Downloads) => Icon::Download,
        Some(InternalPage::Settings) => Icon::Settings,
        None if tab.crashed.is_some() || tab.failure.is_some() => Icon::Warning,
        None => Icon::Globe,
    }
}

/// The active tab is joined to the toolbar below it by two small outward curves.
fn paint_active_background(ui: &Ui, rect: Rect, palette: &Palette) {
    let radius = CornerRadius {
        nw: 10,
        ne: 10,
        sw: 0,
        se: 0,
    };
    ui.painter().rect_filled(rect, radius, palette.toolbar);
    let size = Vec2::splat(8.0);
    let left = Rect::from_min_size(rect.left_bottom() - size, size);
    let right = Rect::from_min_size(rect.right_bottom() - vec2(0.0, size.y), size);
    let outside = [
        (
            left,
            CornerRadius {
                se: 8,
                ..CornerRadius::ZERO
            },
        ),
        (
            right,
            CornerRadius {
                sw: 8,
                ..CornerRadius::ZERO
            },
        ),
    ];
    for (corner, radius) in outside {
        ui.painter().rect_filled(corner, 0.0, palette.toolbar);
        ui.painter().rect_filled(corner, radius, palette.strip);
    }
}

/// Where each tab starts and how wide it is. Tabs shrink to fit, as they do in Chrome.
fn layout(tabs: &[Tab], left: f32, room: f32) -> Vec<(f32, f32)> {
    let pinned: Vec<bool> = tabs.iter().map(|tab| tab.pinned).collect();
    layout_widths(&pinned, room)
        .into_iter()
        .scan(left, |x, width| {
            let start = *x;
            *x += width;
            Some((start, width))
        })
        .collect()
}

fn layout_widths(pinned: &[bool], room: f32) -> Vec<f32> {
    let pinned_count = pinned.iter().filter(|pinned| **pinned).count();
    let normal_count = (pinned.len() - pinned_count).max(1);
    let width = ((room - pinned_count as f32 * PINNED_WIDTH) / normal_count as f32)
        .clamp(MIN_WIDTH, MAX_WIDTH);
    let total = pinned_count as f32 * PINNED_WIDTH + (pinned.len() - pinned_count) as f32 * width;
    // With a great many tabs even the smallest size does not fit, so squeeze them all.
    let squeeze = (room / total.max(1.0)).min(1.0);
    pinned
        .iter()
        .map(|pinned| if *pinned { PINNED_WIDTH } else { width } * squeeze)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_always_fit() {
        assert_eq!(layout_widths(&[false], 1000.0), [MAX_WIDTH]);
        assert_eq!(
            layout_widths(&[true, false, false], 344.0),
            [PINNED_WIDTH, 150.0, 150.0]
        );
        let crowded = layout_widths(&[false; 200], 1000.0);
        assert!((crowded.iter().sum::<f32>() - 1000.0).abs() < 0.5);
        assert!(layout_widths(&[], 100.0).is_empty());
    }
}
