//! Questions that a page asks through the browser: dialogs, menus, pickers and permissions.

use egui::{
    Align2, Area, Color32, Context, Frame, Id, Key, Margin, Order, Pos2, Rect, RichText, Ui, vec2,
};
use servo::{
    AuthenticationRequest, ColorPicker, ContextMenu, ContextMenuAction, ContextMenuItem,
    EmbedderControlId, PermissionFeature, PermissionRequest, RgbColor, SelectElement,
    SelectElementOption, SelectElementOptionOrOptgroup, SimpleDialog,
};
use url::Url;

use crate::command::{Command, OpenIn};
use crate::ui::theme::Palette;
use crate::ui::widgets::{menu_item, primary_button};

pub enum Dialog {
    Simple(EmbedderControlId, SimpleDialog),
    ContextMenu(ContextMenu),
    Select {
        control: SelectElement,
        filter: String,
    },
    Color {
        control: ColorPicker,
        color: [u8; 3],
    },
    Permission {
        site: String,
        request: PermissionRequest,
    },
    Authentication {
        request: AuthenticationRequest,
        username: String,
        password: String,
    },
    /// A link to something other than a web page, such as `mailto:`.
    ExternalLink(Url),
}

/// What became of a dialog after it was shown for one frame.
pub enum Outcome {
    Open,
    Closed,
    /// The user answered a permission question, and the answer should be remembered.
    Permission {
        site: String,
        feature: &'static str,
        allowed: bool,
    },
}

impl Dialog {
    pub fn control_id(&self) -> Option<EmbedderControlId> {
        match self {
            Dialog::Simple(id, _) => Some(*id),
            Dialog::ContextMenu(menu) => Some(menu.id()),
            Dialog::Select { control, .. } => Some(control.id()),
            Dialog::Color { control, .. } => Some(control.id()),
            _ => None,
        }
    }
}

pub fn feature_name(feature: PermissionFeature) -> &'static str {
    match feature {
        PermissionFeature::Geolocation => "Location",
        PermissionFeature::Notifications => "Notifications",
        PermissionFeature::Push => "Push messages",
        PermissionFeature::Midi => "MIDI devices",
        PermissionFeature::Camera => "Camera",
        PermissionFeature::Microphone => "Microphone",
        PermissionFeature::Speaker => "Speakers",
        PermissionFeature::DeviceInfo => "Device information",
        PermissionFeature::BackgroundSync => "Background sync",
        PermissionFeature::Bluetooth => "Bluetooth",
        PermissionFeature::PersistentStorage => "Persistent storage",
        PermissionFeature::ScreenWakeLock(_) => "Keep the screen on",
        PermissionFeature::Gamepad => "Game controllers",
    }
}

/// Show the first dialog in a tab. `view` is where the page is, in points, and `scale` is
/// the number of device pixels for each point.
pub fn show(
    context: &Context,
    slot: &mut Option<Dialog>,
    page: &Url,
    view: Rect,
    scale: f32,
    palette: &Palette,
    commands: &mut Vec<Command>,
) -> Outcome {
    let Some(dialog) = slot.take() else {
        return Outcome::Closed;
    };
    match dialog {
        Dialog::Simple(id, dialog) => simple_dialog(context, slot, id, dialog, page, view, palette),
        Dialog::ContextMenu(menu) => context_menu(context, slot, menu, page, view, scale, commands),
        Dialog::Select { control, filter } => {
            select_menu(context, slot, control, filter, view, scale, palette)
        }
        Dialog::Color { control, color } => {
            color_picker(context, slot, control, color, view, scale)
        }
        Dialog::Permission { site, request } => {
            permission_prompt(context, slot, site, request, view, palette)
        }
        Dialog::Authentication {
            request,
            mut username,
            mut password,
        } => {
            let site = request.url().origin().ascii_serialization();
            let title = if request.for_proxy() {
                "Sign in to the proxy"
            } else {
                "Sign in"
            };
            let answer = modal(context, view, title, |ui| {
                ui.label(RichText::new(&site).color(palette.muted));
                if request.url().scheme() == "http" {
                    let warning = "Your connection to this site is not private";
                    ui.label(RichText::new(warning).color(palette.danger));
                }
                ui.add_space(4.0);
                ui.label("Username");
                let name =
                    ui.add(egui::TextEdit::singleline(&mut username).desired_width(f32::INFINITY));
                focus_first(ui, &name);
                ui.label("Password");
                ui.add(
                    egui::TextEdit::singleline(&mut password)
                        .password(true)
                        .desired_width(f32::INFINITY),
                );
                buttons(ui, palette, "Sign in", Some("Cancel"))
            });
            match answer {
                Some(true) => request.authenticate(username, password),
                Some(false) => drop(request),
                None => {
                    *slot = Some(Dialog::Authentication {
                        request,
                        username,
                        password,
                    });
                    return Outcome::Open;
                }
            }
            Outcome::Closed
        }
        Dialog::ExternalLink(url) => {
            let answer = modal(context, view, "Open another application?", |ui| {
                ui.label(format!(
                    "This page wants to open a “{}” link in another application.",
                    url.scheme()
                ));
                ui.label(
                    RichText::new(crate::ui::widgets::elide(url.as_str(), 120))
                        .color(palette.muted),
                );
                buttons(ui, palette, "Open", Some("Cancel"))
            });
            match answer {
                Some(true) => crate::platform::open_externally(url.as_str()),
                Some(false) => {}
                None => {
                    *slot = Some(Dialog::ExternalLink(url));
                    return Outcome::Open;
                }
            }
            Outcome::Closed
        }
    }
}

/// A centred dialog. Returns the answer once there is one.
fn modal(
    context: &Context,
    view: Rect,
    title: &str,
    content: impl FnOnce(&mut Ui) -> Option<bool>,
) -> Option<bool> {
    let shade = Area::new(Id::new("dialog-shade"))
        .order(Order::Middle)
        .fixed_pos(view.min);
    shade.show(context, |ui| {
        ui.allocate_rect(view, egui::Sense::click_and_drag());
        ui.painter()
            .rect_filled(view, 0.0, Color32::from_black_alpha(90));
    });
    let width = 420.0_f32.min(view.width() - 24.0);
    let mut answer = None;
    Area::new(Id::new("dialog"))
        .order(Order::Foreground)
        .pivot(Align2::CENTER_TOP)
        .fixed_pos(view.center_top() + vec2(0.0, 24.0))
        .show(context, |ui| {
            Frame::popup(ui.style())
                .inner_margin(Margin::same(20))
                .show(ui, |ui| {
                    ui.set_width(width);
                    ui.label(RichText::new(title).size(17.0).strong());
                    ui.add_space(4.0);
                    answer = content(ui);
                });
        });
    if context.input(|input| input.key_pressed(Key::Escape)) {
        answer = Some(false);
    }
    answer
}

/// Give a dialog's first field the keyboard, once, when the dialog appears.
fn focus_first(ui: &Ui, response: &egui::Response) {
    let key = response.id.with("focused-once");
    if !ui.data(|data| data.get_temp::<bool>(key).unwrap_or(false)) {
        ui.data_mut(|data| data.insert_temp(key, true));
        response.request_focus();
    }
}

fn buttons(ui: &mut Ui, palette: &Palette, accept: &str, cancel: Option<&str>) -> Option<bool> {
    ui.add_space(10.0);
    let mut answer = None;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if primary_button(ui, palette, accept).clicked() {
            answer = Some(true);
        }
        if let Some(cancel) = cancel
            && ui.button(cancel).clicked()
        {
            answer = Some(false);
        }
    });
    if ui.input(|input| input.key_pressed(Key::Enter)) {
        answer = Some(true);
    }
    answer
}

fn simple_dialog(
    context: &Context,
    slot: &mut Option<Dialog>,
    id: EmbedderControlId,
    mut dialog: SimpleDialog,
    page: &Url,
    view: Rect,
    palette: &Palette,
) -> Outcome {
    // Always say who is talking, so that a page cannot pass its message off as ours.
    let title = match page.host_str() {
        Some(host) => match page.port() {
            Some(port) => format!("{host}:{port} says"),
            None => format!("{host} says"),
        },
        None => "This page says".into(),
    };
    let answer = modal(context, view, &title, |ui| {
        egui::ScrollArea::vertical()
            .max_height(300.0)
            .show(ui, |ui| {
                ui.add(egui::Label::new(dialog.message()).wrap());
            });
        match &mut dialog {
            SimpleDialog::Alert(_) => buttons(ui, palette, "OK", None),
            SimpleDialog::Confirm(_) => buttons(ui, palette, "OK", Some("Cancel")),
            SimpleDialog::Prompt(prompt) => {
                let mut value = prompt.current_value().to_owned();
                let field =
                    ui.add(egui::TextEdit::singleline(&mut value).desired_width(f32::INFINITY));
                focus_first(ui, &field);
                if field.changed() {
                    prompt.set_current_value(&value);
                }
                buttons(ui, palette, "OK", Some("Cancel"))
            }
        }
    });
    match answer {
        Some(true) => dialog.confirm(),
        Some(false) => dialog.dismiss(),
        None => {
            *slot = Some(Dialog::Simple(id, dialog));
            return Outcome::Open;
        }
    }
    Outcome::Closed
}

fn permission_prompt(
    context: &Context,
    slot: &mut Option<Dialog>,
    site: String,
    request: PermissionRequest,
    view: Rect,
    palette: &Palette,
) -> Outcome {
    let feature = feature_name(request.feature());
    let mut answer = None;
    Area::new(Id::new("permission"))
        .order(Order::Foreground)
        .fixed_pos(view.min + vec2(12.0, 6.0))
        .show(context, |ui| {
            Frame::popup(ui.style())
                .inner_margin(Margin::same(18))
                .show(ui, |ui| {
                    ui.set_width(300.0);
                    ui.label(RichText::new(format!("{site} wants to use")).strong());
                    ui.label(feature);
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Block").clicked() {
                            answer = Some(false);
                        }
                        if primary_button(ui, palette, "Allow").clicked() {
                            answer = Some(true);
                        }
                    });
                });
        });
    let Some(allowed) = answer else {
        *slot = Some(Dialog::Permission { site, request });
        return Outcome::Open;
    };
    if allowed {
        request.allow();
    } else {
        request.deny();
    }
    Outcome::Permission {
        site,
        feature,
        allowed,
    }
}

fn to_points(rect: servo::DeviceIntRect, view: Rect, scale: f32) -> Rect {
    let rect = rect.to_f32();
    Rect::from_min_max(
        view.min + vec2(rect.min.x, rect.min.y) / scale,
        view.min + vec2(rect.max.x, rect.max.y) / scale,
    )
}

/// A floating menu. Reports whether it should close because the user clicked elsewhere.
fn floating_menu(
    context: &Context,
    id: &str,
    position: Pos2,
    view: Rect,
    content: impl FnOnce(&mut Ui),
) -> bool {
    let id = Id::new(id);
    // The click that opened the menu can still be in this frame's input.
    let layer = egui::LayerId::new(Order::Foreground, id);
    let is_new = !context.memory(|memory| memory.areas().visible_last_frame(&layer));
    let response = Area::new(id)
        .order(Order::Foreground)
        .fixed_pos(position)
        .constrain_to(view)
        .show(context, |ui| {
            Frame::menu(ui.style()).show(ui, |ui| content(ui));
        })
        .response;
    let dismissed = context.input(|input| {
        input.key_pressed(Key::Escape)
            || (input.pointer.any_pressed()
                && input
                    .pointer
                    .interact_pos()
                    .is_some_and(|pointer| !response.rect.contains(pointer)))
    });
    dismissed && !is_new
}

fn context_menu(
    context: &Context,
    slot: &mut Option<Dialog>,
    menu: ContextMenu,
    page: &Url,
    view: Rect,
    scale: f32,
    commands: &mut Vec<Command>,
) -> Outcome {
    let mut action: Option<ContextMenuAction> = None;
    let mut done = false;
    let position = to_points(menu.position(), view, scale).left_bottom();
    let info = menu.element_info();
    let is_web = matches!(page.scheme(), "http" | "https" | "file" | "data");

    let dismissed = floating_menu(context, "page-menu", position, view, |ui| {
        ui.set_width(250.0);
        let mut run = |ui: &mut Ui, label: &str, command: Command| {
            if menu_item(ui, label, "").clicked() {
                commands.push(command);
                done = true;
            }
        };
        if let Some(link) = &info.link_url {
            run(
                ui,
                "Open link in new tab",
                Command::Open(link.clone(), OpenIn::BackgroundTab),
            );
            run(
                ui,
                "Open link in new window",
                Command::Open(link.clone(), OpenIn::NewWindow),
            );
            ui.separator();
            run(ui, "Save link as…", download(link, true));
            run(ui, "Copy link address", Command::CopyText(link.to_string()));
            ui.separator();
        }
        if let Some(image) = &info.image_url {
            run(
                ui,
                "Open image in new tab",
                Command::Open(image.clone(), OpenIn::BackgroundTab),
            );
            run(ui, "Save image as…", download(image, true));
            run(
                ui,
                "Copy image address",
                Command::CopyText(image.to_string()),
            );
            ui.separator();
        }
        // Servo knows which of these make sense here. Links and images are handled above.
        let mut previous_was_separator = true;
        for item in menu.items() {
            match item {
                ContextMenuItem::Item {
                    action:
                        ContextMenuAction::CopyLink
                        | ContextMenuAction::OpenLinkInNewWebView
                        | ContextMenuAction::CopyImageLink
                        | ContextMenuAction::OpenImageInNewView,
                    ..
                } => {}
                ContextMenuItem::Item {
                    label,
                    action: item_action,
                    enabled,
                } => {
                    previous_was_separator = false;
                    ui.add_enabled_ui(*enabled, |ui| {
                        if menu_item(ui, label, "").clicked() {
                            action = Some(*item_action);
                        }
                    });
                }
                ContextMenuItem::Separator => {
                    if !previous_was_separator {
                        ui.separator();
                    }
                    previous_was_separator = true;
                }
            }
        }
        if is_web && info.link_url.is_none() && info.image_url.is_none() {
            if !previous_was_separator {
                ui.separator();
            }
            run(ui, "View page source", Command::ViewSource);
            run(ui, "Open console", Command::ToggleConsole);
        }
    });
    if let Some(action) = action {
        menu.select(action);
    } else if done || dismissed {
        menu.dismiss();
    } else {
        *slot = Some(Dialog::ContextMenu(menu));
        return Outcome::Open;
    }
    Outcome::Closed
}

fn download(url: &Url, choose_path: bool) -> Command {
    Command::Download {
        url: url.clone(),
        name: None,
        choose_path,
    }
}

fn select_menu(
    context: &Context,
    slot: &mut Option<Dialog>,
    mut control: SelectElement,
    mut filter: String,
    view: Rect,
    scale: f32,
    palette: &Palette,
) -> Outcome {
    let anchor = to_points(control.position(), view, scale);
    let multiple = control.allow_select_multiple();
    let mut selected = control.selected_options();
    let mut chosen = false;
    let count: usize = control
        .options()
        .iter()
        .map(|entry| match entry {
            SelectElementOptionOrOptgroup::Option(_) => 1,
            SelectElementOptionOrOptgroup::Optgroup { options, .. } => options.len(),
        })
        .sum();

    let dismissed = floating_menu(context, "select-menu", anchor.left_bottom(), view, |ui| {
        let labels = control.options().iter().flat_map(|entry| match entry {
            SelectElementOptionOrOptgroup::Option(option) => std::slice::from_ref(option),
            SelectElementOptionOrOptgroup::Optgroup { options, .. } => options.as_slice(),
        });
        let longest = labels
            .map(|option| option.label.chars().count())
            .max()
            .unwrap_or(0);
        ui.set_width(
            (longest as f32 * 7.5 + 48.0).clamp(anchor.width().clamp(120.0, 480.0), 480.0),
        );
        if count > 15 {
            let field = ui.add(egui::TextEdit::singleline(&mut filter).hint_text("Filter"));
            focus_first(ui, &field);
        }
        let needle = filter.to_lowercase();
        let mut row = |ui: &mut Ui, option: &SelectElementOption, indent: bool| {
            if !option.label.to_lowercase().contains(&needle) {
                return;
            }
            let is_selected = selected.contains(&option.id);
            let label = if indent {
                format!("    {}", option.label)
            } else {
                option.label.clone()
            };
            ui.add_enabled_ui(!option.is_disabled, |ui| {
                let response = ui.selectable_label(is_selected, label);
                if response.clicked() {
                    if !multiple {
                        selected = vec![option.id];
                        chosen = true;
                    } else if is_selected {
                        selected.retain(|other| *other != option.id);
                    } else {
                        selected.push(option.id);
                    }
                }
            });
        };
        egui::ScrollArea::vertical()
            .max_height(320.0)
            .show(ui, |ui| {
                ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| {
                    for entry in control.options() {
                        match entry {
                            SelectElementOptionOrOptgroup::Option(option) => row(ui, option, false),
                            SelectElementOptionOrOptgroup::Optgroup { label, options } => {
                                ui.label(RichText::new(label).strong().color(palette.muted));
                                for option in options {
                                    row(ui, option, true);
                                }
                            }
                        }
                    }
                });
            });
    });
    control.select(selected);
    if chosen || dismissed {
        control.submit();
        return Outcome::Closed;
    }
    *slot = Some(Dialog::Select { control, filter });
    Outcome::Open
}

fn color_picker(
    context: &Context,
    slot: &mut Option<Dialog>,
    mut control: ColorPicker,
    mut color: [u8; 3],
    view: Rect,
    scale: f32,
) -> Outcome {
    let anchor = to_points(control.position(), view, scale);
    let mut done = false;
    let dismissed = floating_menu(context, "color-menu", anchor.left_bottom(), view, |ui| {
        ui.set_width(240.0);
        ui.spacing_mut().slider_width = 232.0;
        let mut value = Color32::from_rgb(color[0], color[1], color[2]);
        if egui::color_picker::color_picker_color32(
            ui,
            &mut value,
            egui::color_picker::Alpha::Opaque,
        ) {
            color = [value.r(), value.g(), value.b()];
        }
        done = ui.button("Done").clicked();
    });
    control.select(Some(RgbColor {
        red: color[0],
        green: color[1],
        blue: color[2],
    }));
    if done || dismissed {
        control.submit();
        return Outcome::Closed;
    }
    *slot = Some(Dialog::Color { control, color });
    Outcome::Open
}
