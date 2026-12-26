//! Widgets shared by the different parts of the interface.

use egui::{
    Align2, Color32, CornerRadius, FontId, Rect, Response, Sense, Stroke, Ui, Vec2, WidgetInfo,
    WidgetType, pos2, vec2,
};

use super::icons::{self, Icon};
use super::theme::Palette;

/// A square button with an icon that lights up under the pointer.
pub fn icon_button(
    ui: &mut Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
) -> Response {
    sized_icon_button(ui, palette, icon, label, enabled, 32.0, 18.0)
}

pub fn sized_icon_button(
    ui: &mut Ui,
    palette: &Palette,
    icon: Icon,
    label: &str,
    enabled: bool,
    size: f32,
    icon_size: f32,
) -> Response {
    let sense = if enabled {
        Sense::click()
    } else {
        Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(size), sense);
    paint_icon_button(ui, palette, rect, &response, icon, enabled, icon_size);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    response.on_hover_text(label)
}

pub fn paint_icon_button(
    ui: &Ui,
    palette: &Palette,
    rect: Rect,
    response: &Response,
    icon: Icon,
    enabled: bool,
    icon_size: f32,
) {
    if enabled && (response.hovered() || response.has_focus()) {
        let fill = if response.is_pointer_button_down_on() {
            palette.pressed
        } else {
            palette.hover
        };
        ui.painter()
            .circle_filled(rect.center(), rect.height() / 2.0, fill);
    }
    let color = if enabled {
        palette.muted
    } else {
        palette.muted.gamma_multiply(0.35)
    };
    let area = Rect::from_center_size(rect.center(), Vec2::splat(icon_size));
    icons::paint(ui.painter(), area, icon, color);
}

pub fn primary_button(ui: &mut Ui, palette: &Palette, text: &str) -> Response {
    ui.add(
        egui::Button::new(egui::RichText::new(text).color(palette.on_accent)).fill(palette.accent),
    )
}

/// An on/off switch.
pub fn switch(ui: &mut Ui, palette: &Palette, value: &mut bool) -> Response {
    let (rect, mut response) = ui.allocate_exact_size(vec2(36.0, 20.0), Sense::click());
    if response.clicked() {
        *value = !*value;
        response.mark_changed();
    }
    response
        .widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *value, ""));
    let position = ui.ctx().animate_bool(response.id, *value);
    let (track, knob) = if *value {
        (palette.accent, palette.on_accent)
    } else {
        (palette.control, palette.muted)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(10), track);
    if !*value {
        let border = Stroke::new(1.5_f32, palette.muted);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            border,
            egui::StrokeKind::Inside,
        );
    }
    let x = egui::lerp(rect.left() + 10.0..=rect.right() - 10.0, position);
    ui.painter()
        .circle_filled(pos2(x, rect.center().y), 5.0 + position, knob);
    response
}

/// A row in a menu, with its keyboard shortcut on the right.
pub fn menu_item(ui: &mut Ui, label: &str, shortcut: &str) -> Response {
    let enabled = ui.is_enabled();
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click());
    if response.hovered() || response.has_focus() {
        let fill = ui.visuals().widgets.hovered.bg_fill;
        ui.painter().rect_filled(rect, CornerRadius::same(6), fill);
    }
    let color = if enabled {
        ui.visuals().text_color()
    } else {
        ui.visuals().text_color().gamma_multiply(0.4)
    };
    let font = FontId::proportional(13.5);
    let shortcut_rect = ui.painter().text(
        rect.right_center() - vec2(10.0, 0.0),
        Align2::RIGHT_CENTER,
        shortcut,
        FontId::proportional(12.0),
        color.gamma_multiply(0.6),
    );
    let room = shortcut_rect.left() - rect.left() - 20.0;
    text_in(
        ui,
        rect.left_center() + vec2(10.0, 0.0),
        room,
        label,
        font,
        color,
    );
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, label));
    response
}

/// Paint one line of text, vertically centred on `position` and cut off at `width`.
pub fn text_in(
    ui: &Ui,
    position: egui::Pos2,
    width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(single_line(text), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(0.0));
    let galley = ui.painter().layout_job(job);
    let rect = Align2::LEFT_CENTER.anchor_size(position, galley.size());
    ui.painter().galley(rect.min, galley, color);
    rect
}

/// Titles from pages can contain line breaks, which would spill out of a row.
pub fn single_line(text: &str) -> String {
    text.chars()
        .take(300)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

pub fn elide(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

/// The site's icon, or a generic one.
pub fn favicon(
    ui: &Ui,
    rect: Rect,
    icon: Option<&egui::TextureHandle>,
    fallback: Icon,
    color: Color32,
) {
    match icon {
        Some(texture) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, uv, Color32::WHITE);
        }
        None => icons::paint(ui.painter(), rect, fallback, color),
    }
}

/// The turning arc shown while a page loads.
pub fn spinner(ui: &Ui, rect: Rect, color: Color32) {
    let time = ui.input(|input| input.time) as f32;
    let start = time * 5.0 % std::f32::consts::TAU;
    let points = icons::arc_points(rect.center(), rect.width() / 2.0 - 1.0, start, start + 4.2);
    ui.painter()
        .add(egui::Shape::line(points, egui::Stroke::new(2.0_f32, color)));
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(33));
}

/// A coloured disc with a letter, for sites whose icon is not known.
pub fn site_badge(ui: &Ui, rect: Rect, name: &str) {
    const COLORS: [Color32; 7] = [
        Color32::from_rgb(0xce, 0x42, 0x2b),
        Color32::from_rgb(0x1a, 0x73, 0xe8),
        Color32::from_rgb(0x18, 0x80, 0x38),
        Color32::from_rgb(0xb0, 0x60, 0x00),
        Color32::from_rgb(0x84, 0x30, 0xce),
        Color32::from_rgb(0x00, 0x7b, 0x83),
        Color32::from_rgb(0xc2, 0x18, 0x5b),
    ];
    let hash = name.bytes().fold(7usize, |hash, byte| {
        hash.wrapping_mul(31).wrapping_add(byte.into())
    });
    ui.painter().circle_filled(
        rect.center(),
        rect.width() / 2.0,
        COLORS[hash % COLORS.len()],
    );
    let letter: String = name.chars().next().unwrap_or('?').to_uppercase().collect();
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        letter,
        FontId::proportional(rect.height() * 0.5),
        Color32::WHITE,
    );
}

/// How a shortcut is written on this platform.
pub fn shortcut(keys: &str) -> String {
    if cfg!(target_os = "macos") {
        keys.replace("Ctrl+", "⌘")
            .replace("Shift+", "⇧")
            .replace("Alt+", "⌥")
    } else {
        keys.to_owned()
    }
}

/// Leave the Escape key to us in a text field. Otherwise egui takes the focus away before
/// anyone can tell what the key was for. Call this after the field was added.
pub fn keep_escape(ui: &Ui, field: egui::Id) {
    ui.memory_mut(|memory| {
        let filter = egui::EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            escape: true,
            tab: false,
        };
        memory.set_focus_lock_filter(field, filter);
    });
}
