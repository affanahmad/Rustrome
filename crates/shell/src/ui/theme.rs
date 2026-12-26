//! Colours and widget styles.

use std::sync::Arc;

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke, Visuals,
};
use rustrome_core::settings::ThemeChoice;

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub strip: Color32,
    pub toolbar: Color32,
    pub field: Color32,
    /// Buttons and text fields on a card or a page.
    pub control: Color32,
    pub hover: Color32,
    pub pressed: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub border: Color32,
    pub page: Color32,
    pub card: Color32,
    pub danger: Color32,
}

pub const LIGHT: Palette = Palette {
    dark: false,
    strip: Color32::from_rgb(0xdd, 0xe3, 0xea),
    toolbar: Color32::from_rgb(0xff, 0xff, 0xff),
    field: Color32::from_rgb(0xee, 0xf1, 0xf6),
    control: Color32::from_rgb(0xee, 0xf1, 0xf6),
    hover: Color32::from_rgba_premultiplied(0x09, 0x0a, 0x0b, 0x16),
    pressed: Color32::from_rgba_premultiplied(0x10, 0x11, 0x13, 0x28),
    text: Color32::from_rgb(0x1f, 0x1f, 0x1f),
    muted: Color32::from_rgb(0x5f, 0x63, 0x68),
    accent: Color32::from_rgb(0x0b, 0x57, 0xd0),
    on_accent: Color32::WHITE,
    border: Color32::from_rgb(0xd5, 0xd9, 0xdf),
    page: Color32::from_rgb(0xf8, 0xfa, 0xfd),
    card: Color32::from_rgb(0xff, 0xff, 0xff),
    danger: Color32::from_rgb(0xb3, 0x26, 0x1e),
};

pub const DARK: Palette = Palette {
    dark: true,
    strip: Color32::from_rgb(0x1f, 0x20, 0x20),
    toolbar: Color32::from_rgb(0x3c, 0x3c, 0x3c),
    field: Color32::from_rgb(0x28, 0x2a, 0x2c),
    control: Color32::from_rgb(0x3f, 0x41, 0x45),
    hover: Color32::from_rgba_premultiplied(0x18, 0x18, 0x18, 0x18),
    pressed: Color32::from_rgba_premultiplied(0x2a, 0x2a, 0x2a, 0x2a),
    text: Color32::from_rgb(0xe3, 0xe3, 0xe3),
    muted: Color32::from_rgb(0xab, 0xaf, 0xb4),
    accent: Color32::from_rgb(0xa8, 0xc7, 0xfa),
    on_accent: Color32::from_rgb(0x06, 0x2e, 0x6f),
    border: Color32::from_rgb(0x50, 0x52, 0x55),
    page: Color32::from_rgb(0x20, 0x21, 0x24),
    card: Color32::from_rgb(0x2b, 0x2c, 0x2f),
    danger: Color32::from_rgb(0xf2, 0xb8, 0xb5),
};

/// Darker than the dark theme, so that private windows are easy to tell apart.
pub const INCOGNITO: Palette = Palette {
    strip: Color32::from_rgb(0x0e, 0x0e, 0x10),
    toolbar: Color32::from_rgb(0x2a, 0x2a, 0x32),
    field: Color32::from_rgb(0x17, 0x17, 0x1c),
    control: Color32::from_rgb(0x38, 0x38, 0x43),
    page: Color32::from_rgb(0x17, 0x17, 0x1c),
    card: Color32::from_rgb(0x24, 0x24, 0x2b),
    border: Color32::from_rgb(0x44, 0x44, 0x4f),
    accent: Color32::from_rgb(0xc9, 0xb8, 0xff),
    on_accent: Color32::from_rgb(0x2a, 0x17, 0x5e),
    ..DARK
};

pub fn palette(choice: ThemeChoice, system_is_dark: bool, incognito: bool) -> Palette {
    if incognito {
        return INCOGNITO;
    }
    match choice {
        ThemeChoice::Light => LIGHT,
        ThemeChoice::Dark => DARK,
        ThemeChoice::System if system_is_dark => DARK,
        ThemeChoice::System => LIGHT,
    }
}

pub fn apply(context: &Context, palette: &Palette) {
    let mut visuals = if palette.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    visuals.override_text_color = Some(palette.text);
    visuals.panel_fill = palette.page;
    visuals.window_fill = palette.card;
    visuals.window_stroke = Stroke::new(1.0_f32, palette.border);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.extreme_bg_color = palette.control;
    visuals.hyperlink_color = palette.accent;
    visuals.selection.bg_fill =
        palette
            .accent
            .gamma_multiply(if palette.dark { 0.4 } else { 0.25 });
    visuals.selection.stroke = Stroke::new(1.0_f32, palette.text);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    let radius = CornerRadius::same(8);
    for (widget, fill) in [
        (&mut visuals.widgets.inactive, palette.control),
        (
            &mut visuals.widgets.hovered,
            blend(palette.control, palette.hover),
        ),
        (
            &mut visuals.widgets.active,
            blend(palette.control, palette.pressed),
        ),
        (
            &mut visuals.widgets.open,
            blend(palette.control, palette.hover),
        ),
    ] {
        widget.corner_radius = radius;
        widget.bg_fill = fill;
        widget.weak_bg_fill = fill;
        widget.bg_stroke = Stroke::NONE;
        widget.fg_stroke = Stroke::new(1.0_f32, palette.text);
        widget.expansion = 0.0;
    }
    context.set_theme(if palette.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    });
    context.all_styles_mut(|style| {
        style.visuals = visuals.clone();
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
        style.spacing.interact_size.y = 28.0;
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.menu_margin = egui::Margin::same(6);
        style.interaction.selectable_labels = false;
        style.interaction.tooltip_delay = 0.4;
    });
}

/// Paint `over`, which may be translucent, on top of an opaque colour.
fn blend(base: Color32, over: Color32) -> Color32 {
    base.blend(over)
}

/// Fonts that cover scripts the built-in font lacks. Page titles come in every language.
const FALLBACK_FONTS: &[&str] = &[
    // Linux
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/wqy/wqy-microhei.ttc",
    "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
    "/usr/share/fonts/truetype/noto/NotoSansThai-Regular.ttf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    // macOS
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/System/Library/Fonts/AppleSDGothicNeo.ttc",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    // Windows
    "C:\\Windows\\Fonts\\msyh.ttc",
    "C:\\Windows\\Fonts\\malgun.ttf",
    "C:\\Windows\\Fonts\\segoeui.ttf",
];

pub fn install_fonts(context: &Context) {
    let mut fonts = FontDefinitions::default();
    for path in FALLBACK_FONTS {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        fonts
            .font_data
            .insert((*path).to_owned(), Arc::new(FontData::from_owned(bytes)));
        for family in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts
                .families
                .entry(family)
                .or_default()
                .push((*path).to_owned());
        }
    }
    context.set_fonts(fonts);
}
