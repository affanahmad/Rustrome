//! The JavaScript console, docked below the page.

use egui::{
    Color32, FontId, Frame, Id, Key, Margin, Modifiers, Panel, RichText, ScrollArea, TextEdit, Ui,
};

use super::icons::Icon;
use super::theme::Palette;
use super::widgets;
use crate::command::Command;
use crate::tab::{Console, ConsoleKind};

#[derive(Default)]
pub struct ConsolePanel {
    input: String,
    filter: String,
    history: Vec<String>,
    /// Where in the history the up arrow has got to.
    recalled: Option<usize>,
    focused: bool,
}

impl ConsolePanel {
    pub fn show(
        &mut self,
        ui: &mut Ui,
        console: &mut Console,
        palette: &Palette,
        commands: &mut Vec<Command>,
    ) {
        Panel::bottom("console")
            .resizable(true)
            .default_size(240.0)
            .min_size(120.0)
            .frame(
                Frame::new()
                    .fill(palette.card)
                    .inner_margin(Margin::symmetric(10, 6)),
            )
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Console").strong());
                    ui.add(
                        TextEdit::singleline(&mut self.filter)
                            .hint_text("Filter")
                            .desired_width(180.0),
                    );
                    let trash = widgets::sized_icon_button(
                        ui,
                        palette,
                        Icon::Trash,
                        "Clear",
                        true,
                        26.0,
                        15.0,
                    );
                    if trash.clicked() {
                        console.entries.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let close = widgets::sized_icon_button(
                            ui,
                            palette,
                            Icon::Close,
                            "Close console",
                            true,
                            26.0,
                            14.0,
                        );
                        if close.clicked() {
                            commands.push(Command::ToggleConsole);
                        }
                    });
                });
                ui.separator();
                let filter = self.filter.to_lowercase();
                let height = (ui.available_height() - 34.0).max(40.0);
                ScrollArea::vertical()
                    .max_height(height)
                    .min_scrolled_height(height)
                    .auto_shrink(false)
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let visible = console.entries.iter().filter(|entry| {
                            filter.is_empty() || entry.text.to_lowercase().contains(&filter)
                        });
                        for entry in visible {
                            let (mark, color) = style(entry.kind, palette);
                            let text = format!("{mark} {}", widgets::elide(&entry.text, 5000));
                            let text = RichText::new(text)
                                .font(FontId::monospace(12.5))
                                .color(color);
                            ui.add(egui::Label::new(text).wrap().selectable(true));
                        }
                    });
                self.prompt(ui, palette, commands);
            });
    }

    fn prompt(&mut self, ui: &mut Ui, palette: &Palette, commands: &mut Vec<Command>) {
        let id = Id::new("console-input");
        if ui.memory(|memory| memory.has_focus(id)) {
            let (enter, up, down) = ui.input_mut(|input| {
                (
                    input.consume_key(Modifiers::NONE, Key::Enter),
                    input.consume_key(Modifiers::NONE, Key::ArrowUp),
                    input.consume_key(Modifiers::NONE, Key::ArrowDown),
                )
            });
            if enter && !self.input.trim().is_empty() {
                let script = std::mem::take(&mut self.input);
                self.history.push(script.clone());
                self.recalled = None;
                commands.push(Command::Evaluate(script));
            }
            if up && !self.history.is_empty() {
                let index = self
                    .recalled
                    .unwrap_or(self.history.len())
                    .saturating_sub(1);
                self.recalled = Some(index);
                self.input = self.history[index].clone();
            }
            if down && let Some(index) = self.recalled {
                self.recalled = (index + 1 < self.history.len()).then_some(index + 1);
                self.input = self
                    .recalled
                    .map(|index| self.history[index].clone())
                    .unwrap_or_default();
            }
        }
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("›")
                    .font(FontId::monospace(15.0))
                    .color(palette.accent),
            );
            let field = ui.add(
                TextEdit::singleline(&mut self.input)
                    .id(id)
                    .font(FontId::monospace(12.5))
                    .frame(Frame::NONE)
                    .hint_text("Run JavaScript on this page")
                    .desired_width(f32::INFINITY),
            );
            if !std::mem::replace(&mut self.focused, true) {
                field.request_focus();
            }
        });
    }
}

fn style(kind: ConsoleKind, palette: &Palette) -> (&'static str, Color32) {
    match kind {
        ConsoleKind::Message => (" ", palette.text),
        ConsoleKind::Warning if palette.dark => ("⚠", Color32::from_rgb(0xfd, 0xd6, 0x63)),
        ConsoleKind::Warning => ("⚠", Color32::from_rgb(0x8a, 0x5a, 0x00)),
        ConsoleKind::Error => ("✖", palette.danger),
        ConsoleKind::Input => ("›", palette.muted),
        ConsoleKind::Result => ("‹", palette.accent),
    }
}
