//! One browser window: a native window, its tabs, and the way input reaches them.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{LayerId, Order, PaintCallback, Popup, Rect};
use egui_glow::{CallbackFn, EguiGlow};
use euclid::{Point2D, Scale, Size2D};
use rustrome_core::downloads::Downloads;
use rustrome_core::profile::Profile;
use rustrome_core::settings::ThemeChoice;
use servo::{
    CompositionEvent, CompositionState, DeviceIntPoint, DeviceIntRect, DeviceIntSize, DevicePoint,
    ImeEvent, InputEvent, InputEventId, InputEventResult, InputMethodControl, MouseButtonAction,
    MouseButtonEvent, MouseLeftViewportEvent, MouseMoveEvent, OffscreenRenderingContext,
    RenderingContext, ScreenGeometry, Theme, TouchEvent, TouchId, TouchPointerType, WebView,
    WebViewBuilder, WebViewId, WheelDelta, WheelEvent, WheelMode, WindowRenderingContext,
};
use url::Url;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::ModifiersState;
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Fullscreen, Icon, Window, WindowId};

use crate::command::Command;
use crate::dialogs::Dialog;
use crate::engine::{Delegate, Engine};
use crate::input;
use crate::shortcuts::{self, Priority};
use crate::tab::Tab;
use crate::ui::theme::{self, Palette};
use crate::ui::{Layout, UiState, View, icons};

/// How far one notch of a mouse wheel scrolls, in device pixels.
const WHEEL_NOTCH: f32 = 76.0;
/// How long a page may take to say whether it wants a key that is also a shortcut.
const PAGE_PATIENCE: Duration = Duration::from_millis(500);
const MIN_SIZE: LogicalSize<f64> = LogicalSize::new(420.0, 320.0);

/// Called when egui wants to be drawn again after a delay.
pub type RepaintCallback = Box<dyn Fn(WindowId, Duration) + Send + Sync>;

pub struct BrowserWindow {
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub ui: UiState,
    egui: EguiGlow,
    delegate: Rc<Delegate>,
    /// Where pages are drawn. The result is copied into the window with the interface.
    context: Rc<OffscreenRenderingContext>,
    window_context: Rc<WindowRenderingContext>,
    layout: Layout,
    /// The current page has something new to draw.
    page_changed: bool,
    pointer: PhysicalPosition<f64>,
    pointer_over_page: bool,
    /// Mouse buttons pressed on the page. It keeps receiving events until they are released.
    page_buttons: Vec<MouseButton>,
    modifiers: ModifiersState,
    /// Shortcuts waiting to hear whether the page wants the key for itself, and since when.
    pending_shortcuts: HashMap<InputEventId, (Command, Instant)>,
    input_method: Option<InputMethodControl>,
    composing: bool,
    page_has_focus: bool,
    has_focus: bool,
    palette: Palette,
    title: String,
    shown: bool,
    // Last, because the rendering contexts must be gone before their window is.
    window: Window,
}

impl BrowserWindow {
    pub fn new(
        event_loop: &ActiveEventLoop,
        engine: &Engine,
        profile: &Profile,
        size: (u32, u32),
        repaint: RepaintCallback,
    ) -> Result<Self, String> {
        let attributes = Window::default_attributes()
            .with_title("Rustrome")
            .with_inner_size(LogicalSize::new(size.0, size.1))
            .with_min_inner_size(MIN_SIZE)
            .with_window_icon(Icon::from_rgba(icons::logo_pixels(64), 64, 64).ok())
            // Shown after the first frame, so that it does not start out as a blank rectangle.
            .with_visible(false);
        #[cfg(target_os = "linux")]
        let attributes = {
            use winit::platform::wayland::WindowAttributesExtWayland;
            use winit::platform::x11::WindowAttributesExtX11;
            let attributes =
                WindowAttributesExtWayland::with_name(attributes, "rustrome", "Rustrome");
            WindowAttributesExtX11::with_name(attributes, "rustrome", "Rustrome")
        };
        let window = event_loop
            .create_window(attributes)
            .map_err(|error| format!("could not create a window: {error}"))?;

        let handle_error = |error| format!("could not use the window: {error}");
        let window_context = WindowRenderingContext::new(
            event_loop.display_handle().map_err(handle_error)?,
            window.window_handle().map_err(handle_error)?,
            window.inner_size(),
        )
        .map(Rc::new)
        .map_err(|error| format!("could not start OpenGL: {error:?}"))?;
        window_context
            .make_current()
            .map_err(|error| format!("could not start OpenGL: {error:?}"))?;
        let context = Rc::new(window_context.offscreen_context(window.inner_size()));

        let egui = EguiGlow::new(event_loop, context.glow_gl_api(), None, None, false);
        theme::install_fonts(&egui.egui_ctx);
        egui.egui_ctx.options_mut(|options| {
            // Ctrl and + zooms the page, not the interface.
            options.zoom_with_keyboard = false;
            // A second pass would run the interface, and collect its commands, twice.
            options.max_passes = std::num::NonZeroUsize::MIN;
        });
        let id = window.id();
        egui.egui_ctx
            .set_request_repaint_callback(move |info| repaint(id, info.delay));
        let palette = palette_for(profile, &window);
        theme::apply(&egui.egui_ctx, &palette);

        let window = Self {
            tabs: Vec::new(),
            active: 0,
            ui: UiState::default(),
            egui,
            delegate: Delegate::new(engine.queue.clone()),
            context,
            window_context,
            layout: Layout {
                content: Rect::NOTHING,
                shows_web: false,
            },
            page_changed: false,
            pointer: PhysicalPosition::default(),
            pointer_over_page: false,
            page_buttons: Vec::new(),
            modifiers: ModifiersState::empty(),
            pending_shortcuts: HashMap::new(),
            input_method: None,
            composing: false,
            page_has_focus: false,
            has_focus: true,
            palette,
            title: String::new(),
            shown: false,
            window,
        };
        window.update_geometry();
        Ok(window)
    }

    pub fn id(&self) -> WindowId {
        self.window.id()
    }

    pub fn native(&self) -> &Window {
        &self.window
    }

    pub fn egui_context(&self) -> &egui::Context {
        &self.egui.egui_ctx
    }

    pub fn redraw(&self) {
        self.window.request_redraw();
    }

    pub fn rendering_context(&self) -> Rc<OffscreenRenderingContext> {
        self.context.clone()
    }

    pub fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    pub fn active_tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    pub fn position(&self, id: WebViewId) -> Option<usize> {
        self.tabs.iter().position(|tab| tab.id() == id)
    }

    /// Finish setting up a web view for a tab in this window.
    pub fn build_webview(&self, builder: WebViewBuilder, engine: &Engine) -> WebView {
        let webview = builder
            .delegate(self.delegate.clone())
            .user_content_manager(engine.user_content.clone())
            .hidpi_scale_factor(self.scale())
            .build();
        webview.notify_theme_change(self.page_theme());
        webview
    }

    pub fn create_tab(&self, engine: &Engine, url: Url) -> Tab {
        let context: Rc<dyn RenderingContext> = self.context.clone();
        let builder = WebViewBuilder::new(&engine.servo, context).url(url.clone());
        Tab::new(self.build_webview(builder, engine), url)
    }

    pub fn insert_tab(&mut self, tab: Tab, position: usize, activate: bool) {
        // Pinned tabs always come first.
        let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
        let position = if tab.pinned {
            position.min(pinned)
        } else {
            position.clamp(pinned, self.tabs.len())
        };
        tab.webview.hide();
        self.tabs.insert(position, tab);
        if self.tabs.len() > 1 && position <= self.active {
            self.active += 1;
        }
        if activate || self.tabs.len() == 1 {
            self.activate(position);
        }
        self.redraw();
    }

    pub fn activate(&mut self, index: usize) {
        let Some(tab) = self.tabs.get(index) else {
            return;
        };
        for (other, tab) in self.tabs.iter().enumerate() {
            if other != index {
                tab.webview.set_focused(false);
                tab.webview.hide();
            }
        }
        tab.webview.show();
        self.active = index;
        self.page_changed = true;
        // Whatever belonged to the previous page goes away with it.
        self.page_has_focus = false;
        self.page_buttons.clear();
        self.pending_shortcuts.clear();
        self.close_input_method();
        self.ui.omnibox.reset();
        self.ui.find = None;
        self.ui.tooltip = None;
        self.release_focus();
        self.redraw();
    }

    /// Take a tab out of the window. The window may be left without any.
    pub fn remove_tab(&mut self, index: usize) -> Tab {
        let was_active = index == self.active;
        let tab = self.tabs.remove(index);
        if index < self.active || self.active == self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if was_active && !self.tabs.is_empty() {
            self.activate(self.active);
        }
        self.redraw();
        tab
    }

    pub fn move_tab(&mut self, id: WebViewId, position: usize) {
        let Some(from) = self.position(id) else {
            return;
        };
        let active = self.active_tab().id();
        let tab = self.tabs.remove(from);
        let pinned = self.tabs.iter().filter(|tab| tab.pinned).count();
        let position = if tab.pinned {
            position.min(pinned)
        } else {
            position.clamp(pinned, self.tabs.len())
        };
        self.tabs.insert(position, tab);
        self.active = self.position(active).unwrap_or(0);
        self.redraw();
    }

    /// Lay out and draw everything. Returns what the user asked for in the meantime.
    pub fn draw(
        &mut self,
        profile: &mut Profile,
        downloads: &Downloads,
        can_reopen: bool,
        user_agent: &str,
    ) -> Vec<Command> {
        if self.tabs.is_empty() || self.window.inner_size().width == 0 {
            return Vec::new();
        }
        if let Err(error) = self.context.make_current() {
            log::error!("Could not draw the window: {error:?}");
            return Vec::new();
        }
        self.show_title();

        let mut commands = Vec::new();
        let Self {
            tabs,
            active,
            ui: state,
            egui,
            context,
            layout,
            page_changed,
            pointer_over_page,
            palette,
            window,
            ..
        } = self;
        egui.run(window, |ui| {
            let mut view = View {
                tabs,
                active: *active,
                state,
                profile,
                downloads,
                palette: *palette,
                can_reopen,
                user_agent,
                commands: Vec::new(),
            };
            *layout = view.show(ui);
            commands.append(&mut view.commands);
            if !layout.shows_web {
                return;
            }
            let webview = &tabs[*active].webview;
            if *pointer_over_page {
                ui.ctx().set_cursor_icon(input::cursor(webview.cursor()));
            }
            show_page(ui.ctx(), webview, context, layout.content, page_changed);
        });
        self.update_focus();
        self.update_pointer_target();

        if let Err(error) = self.context.make_current() {
            log::error!("Could not draw the window: {error:?}");
            return commands;
        }
        let window_context = self.context.parent_context();
        window_context.prepare_for_rendering();
        self.window.pre_present_notify();
        // What nothing is drawn on would otherwise show an earlier frame.
        let background = self.palette.page.to_normalized_gamma_f32();
        self.egui
            .painter
            .clear(self.window.inner_size().into(), background);
        self.egui.paint(&self.window);
        window_context.present();
        if !self.shown {
            self.shown = true;
            self.window.set_visible(true);
        }
        commands
    }

    fn show_title(&mut self) {
        let title = format!("{} – Rustrome", self.active_tab().display_title());
        if title != self.title {
            self.window.set_title(&title);
            self.title = title;
        }
    }

    pub fn page_ready(&mut self) {
        self.page_changed = true;
        self.redraw();
    }

    /// Handle an event from the operating system. Returns what the user asked for with it.
    pub fn handle_event(&mut self, event: &WindowEvent) -> Vec<Command> {
        let mut commands = Vec::new();
        match event {
            WindowEvent::Resized(size) => {
                if size.width > 0 && size.height > 0 {
                    self.window_context.resize(*size);
                }
                self.update_geometry();
                self.pass_to_egui(event);
                self.redraw();
            }
            WindowEvent::Moved(_) => self.update_geometry(),
            WindowEvent::ScaleFactorChanged { .. } => {
                self.pass_to_egui(event);
                for tab in &self.tabs {
                    tab.webview.set_hidpi_scale_factor(self.scale());
                }
                self.update_geometry();
            }
            WindowEvent::Focused(focused) => {
                self.has_focus = *focused;
                self.pass_to_egui(event);
                self.update_focus();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                self.pass_to_egui(event);
            }
            WindowEvent::KeyboardInput { event: key, .. } => self.key(event, key, &mut commands),
            WindowEvent::Ime(ime) => {
                if self.page_gets_keys() {
                    self.compose(ime);
                } else {
                    self.pass_to_egui(event);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.pointer = *position;
                self.pass_to_egui(event);
                self.update_pointer_target();
                if self.pointer_over_page || !self.page_buttons.is_empty() {
                    let point = self.page_point(self.pointer);
                    let event = MouseMoveEvent::new(point.into());
                    self.send(InputEvent::MouseMove(event));
                }
            }
            WindowEvent::CursorLeft { .. } => {
                self.pass_to_egui(event);
                self.leave_page();
            }
            WindowEvent::MouseInput { state, button, .. } => {
                self.mouse_button(event, *state, *button, &mut commands);
            }
            WindowEvent::MouseWheel { delta, .. } => self.wheel(event, *delta, &mut commands),
            WindowEvent::Touch(touch) => {
                self.pass_to_egui(event);
                if self.is_over_page(touch.location) {
                    self.release_focus();
                    self.send(InputEvent::Touch(TouchEvent::new(
                        input::touch_phase(touch.phase),
                        TouchId(touch.id as i32),
                        self.page_point(touch.location).into(),
                        TouchPointerType::Touch,
                    )));
                }
            }
            WindowEvent::PinchGesture { delta, .. } => {
                if self.pointer_over_page {
                    let center = self.page_point(self.pointer);
                    self.active_tab()
                        .webview
                        .adjust_pinch_zoom(*delta as f32 + 1.0, center);
                }
            }
            WindowEvent::DroppedFile(path) => {
                if let Ok(url) = Url::from_file_path(path) {
                    commands.push(Command::Open(url, crate::command::OpenIn::CurrentTab));
                }
            }
            WindowEvent::CloseRequested => commands.push(Command::CloseWindow),
            _ => self.pass_to_egui(event),
        }
        commands
    }

    fn pass_to_egui(&mut self, event: &WindowEvent) {
        if self.egui.on_window_event(&self.window, event).repaint {
            self.redraw();
        }
    }

    fn send(&self, event: InputEvent) -> Option<InputEventId> {
        let tab = self.tabs.get(self.active)?;
        Some(tab.webview.notify_input_event(event))
    }

    fn key(&mut self, event: &WindowEvent, key: &KeyEvent, commands: &mut Vec<Command>) {
        let keyboard = input::keyboard_event(key, self.modifiers);
        let shortcut = shortcuts::find(&keyboard);
        if let Some((command, Priority::Reserved)) = shortcut {
            commands.push(command);
            return;
        }
        if self.page_gets_keys() {
            let id = self.send(InputEvent::Keyboard(keyboard));
            if let (Some(id), Some((command, _))) = (id, shortcut) {
                self.pending_shortcuts.insert(id, (command, Instant::now()));
            }
            return;
        }
        self.pass_to_egui(event);
        match shortcut {
            // Text fields, menus and dialogs have their own use for Escape.
            Some((Command::Dismiss, _)) if self.interface_is_busy() => {}
            Some((command, _)) => commands.push(command),
            None => {}
        }
    }

    /// The page has answered whether it wants a key. If not, the shortcut can go ahead.
    pub fn input_handled(&mut self, id: InputEventId, result: InputEventResult) -> Option<Command> {
        let (command, _) = self.pending_shortcuts.remove(&id)?;
        let kept = InputEventResult::DefaultPrevented | InputEventResult::Consumed;
        (!result.intersects(kept)).then_some(command)
    }

    /// Shortcuts that the page took too long to answer for. A page that hangs must not keep
    /// anyone from switching tabs or stopping it.
    pub fn overdue_shortcuts(&mut self, now: Instant) -> Vec<Command> {
        self.pending_shortcuts
            .extract_if(|_, (_, since)| *since + PAGE_PATIENCE <= now)
            .map(|(_, (command, _))| command)
            .collect()
    }

    /// When the first of the waiting shortcuts will be overdue.
    pub fn shortcut_deadline(&self) -> Option<Instant> {
        let since = self
            .pending_shortcuts
            .values()
            .map(|(_, since)| *since)
            .min()?;
        Some(since + PAGE_PATIENCE)
    }

    fn mouse_button(
        &mut self,
        event: &WindowEvent,
        state: ElementState,
        button: MouseButton,
        commands: &mut Vec<Command>,
    ) {
        let action = match state {
            ElementState::Pressed => MouseButtonAction::Down,
            ElementState::Released => MouseButtonAction::Up,
        };
        if matches!(button, MouseButton::Back | MouseButton::Forward) {
            if state == ElementState::Pressed {
                commands.push(if button == MouseButton::Back {
                    Command::Back
                } else {
                    Command::Forward
                });
            }
            return;
        }
        let over_page = self.is_over_page(self.pointer);
        self.pass_to_egui(event);
        match state {
            ElementState::Pressed if over_page => {
                self.release_focus();
                self.page_buttons.push(button);
            }
            ElementState::Released if self.page_buttons.contains(&button) => {
                self.page_buttons.retain(|other| *other != button);
            }
            _ => return,
        }
        self.ui.tooltip = None;
        self.send(InputEvent::MouseButton(MouseButtonEvent::new(
            action,
            input::mouse_button(button),
            self.page_point(self.pointer).into(),
        )));
    }

    fn wheel(&mut self, event: &WindowEvent, delta: MouseScrollDelta, commands: &mut Vec<Command>) {
        if !self.is_over_page(self.pointer) {
            self.pass_to_egui(event);
            return;
        }
        let (mut x, mut y) = match delta {
            MouseScrollDelta::LineDelta(x, y) => {
                ((x * WHEEL_NOTCH) as f64, (y * WHEEL_NOTCH) as f64)
            }
            MouseScrollDelta::PixelDelta(delta) => (delta.x, delta.y),
        };
        let zooms = if cfg!(target_os = "macos") {
            self.modifiers.super_key()
        } else {
            self.modifiers.control_key()
        };
        if zooms {
            if y != 0.0 {
                commands.push(if y > 0.0 {
                    Command::ZoomIn
                } else {
                    Command::ZoomOut
                });
            }
            return;
        }
        if self.modifiers.shift_key() && x == 0.0 && !cfg!(target_os = "macos") {
            (x, y) = (y, 0.0);
        }
        self.ui.tooltip = None;
        self.send(InputEvent::Wheel(WheelEvent::new(
            WheelDelta {
                x,
                y,
                z: 0.0,
                mode: WheelMode::DeltaPixel,
            },
            self.page_point(self.pointer).into(),
            input::modifiers(self.modifiers),
        )));
    }

    fn compose(&mut self, ime: &Ime) {
        let composition = |state, data: &str| {
            InputEvent::Ime(ImeEvent::Composition(CompositionEvent {
                state,
                data: data.to_owned(),
            }))
        };
        match ime {
            Ime::Enabled => {}
            Ime::Preedit(text, _) => {
                if text.is_empty() && !self.composing {
                    return;
                }
                if !self.composing {
                    self.composing = true;
                    self.send(composition(CompositionState::Start, ""));
                }
                self.send(composition(CompositionState::Update, text));
            }
            Ime::Commit(text) => {
                if !self.composing {
                    self.send(composition(CompositionState::Start, ""));
                }
                self.composing = false;
                self.send(composition(CompositionState::Update, text));
                self.send(composition(CompositionState::End, text));
            }
            Ime::Disabled => {
                self.composing = false;
                // When it is not us who closed the input method, the user did.
                if self.input_method.take().is_some() {
                    self.send(InputEvent::Ime(ImeEvent::Dismissed));
                }
            }
        }
    }

    pub fn show_input_method(&mut self, control: InputMethodControl) {
        self.input_method = Some(control);
        if self.page_has_focus {
            self.enable_input_method();
        }
    }

    fn enable_input_method(&self) {
        let Some(control) = &self.input_method else {
            return;
        };
        let position = control.position();
        let origin = self.content_origin();
        self.window.set_ime_allowed(true);
        self.window.set_ime_cursor_area(
            PhysicalPosition::new(
                position.min.x as f64 + origin.x as f64,
                position.min.y as f64 + origin.y as f64,
            ),
            PhysicalSize::new(position.width().max(1), position.height().max(1)),
        );
    }

    /// Close a control that the page no longer needs.
    pub fn hide_control(&mut self, tab: WebViewId, id: servo::EmbedderControlId) {
        if self
            .input_method
            .as_ref()
            .is_some_and(|control| control.id() == id)
        {
            self.close_input_method();
        }
        if self
            .ui
            .tooltip
            .as_ref()
            .is_some_and(|tooltip| tooltip.id == id)
        {
            self.ui.tooltip = None;
        }
        if let Some(index) = self.position(tab) {
            self.tabs[index]
                .dialogs
                .retain(|dialog| dialog.control_id() != Some(id));
        }
        self.redraw();
    }

    fn close_input_method(&mut self) {
        self.composing = false;
        if self.input_method.take().is_some() && self.page_has_focus {
            self.window.set_ime_allowed(false);
        }
    }

    /// Whether keys go to the page rather than to the interface.
    fn page_gets_keys(&self) -> bool {
        self.layout.shows_web && !self.interface_is_busy()
    }

    /// Whether a text field, menu or dialog of ours has the user's attention.
    fn interface_is_busy(&self) -> bool {
        let context = &self.egui.egui_ctx;
        context.egui_wants_keyboard_input()
            || self.has_open_menu()
            || context.memory(|memory| memory.top_modal_layer().is_some())
    }

    fn has_open_menu(&self) -> bool {
        let dialog = self
            .tabs
            .get(self.active)
            .and_then(|tab| tab.dialogs.front());
        let blocks = dialog.is_some_and(|dialog| !matches!(dialog, Dialog::Permission { .. }));
        blocks || Popup::is_any_open(&self.egui.egui_ctx)
    }

    /// Take the keyboard away from whichever text field of ours has it.
    pub fn release_focus(&self) {
        self.egui.egui_ctx.memory_mut(|memory| {
            if let Some(id) = memory.focused() {
                memory.surrender_focus(id);
            }
        });
    }

    fn update_focus(&mut self) {
        let wants_keyboard = self.egui.egui_ctx.egui_wants_keyboard_input();
        let focused = self.has_focus && self.layout.shows_web && !wants_keyboard;
        if focused == self.page_has_focus {
            return;
        }
        self.page_has_focus = focused;
        if let Some(tab) = self.tabs.get(self.active) {
            tab.webview.set_focused(focused);
        }
        if focused {
            self.enable_input_method();
        }
    }

    fn update_pointer_target(&mut self) {
        let over_page = self.is_over_page(self.pointer);
        if self.pointer_over_page && !over_page {
            self.leave_page();
        }
        self.pointer_over_page = over_page;
    }

    fn leave_page(&mut self) {
        if std::mem::take(&mut self.pointer_over_page) && self.page_buttons.is_empty() {
            self.ui.tooltip = None;
            self.send(InputEvent::MouseLeftViewport(
                MouseLeftViewportEvent::default(),
            ));
        }
    }

    fn is_over_page(&self, position: PhysicalPosition<f64>) -> bool {
        if !self.layout.shows_web || self.has_open_menu() {
            return false;
        }
        let scale = self.egui.egui_ctx.pixels_per_point();
        let point = egui::pos2(position.x as f32 / scale, position.y as f32 / scale);
        let mut content = self.layout.content;
        if self.ui.console.is_some() {
            // Leave room for the handle that resizes the console.
            content.max.y -= 4.0;
        }
        content.contains(point)
            && self
                .egui
                .egui_ctx
                .layer_id_at(point)
                .is_none_or(|layer| layer.order == Order::Background)
    }

    fn content_origin(&self) -> DevicePoint {
        let scale = self.egui.egui_ctx.pixels_per_point();
        let origin = self.layout.content.min;
        Point2D::new((origin.x * scale).round(), (origin.y * scale).round())
    }

    fn page_point(&self, position: PhysicalPosition<f64>) -> DevicePoint {
        let origin = self.content_origin();
        Point2D::new(position.x as f32 - origin.x, position.y as f32 - origin.y)
    }

    fn scale<T, U>(&self) -> Scale<f32, T, U> {
        Scale::new(self.window.scale_factor() as f32)
    }

    fn update_geometry(&self) {
        let monitor = self
            .window
            .current_monitor()
            .or_else(|| self.window.available_monitors().next());
        let Some(monitor) = monitor else { return };
        let to_size = |size: PhysicalSize<u32>| -> DeviceIntSize {
            Size2D::new(size.width as i32, size.height as i32)
        };
        let position = self.window.outer_position().unwrap_or_default();
        self.delegate.geometry.set(Some(ScreenGeometry {
            size: to_size(monitor.size()),
            available_size: to_size(monitor.size()),
            window_rect: DeviceIntRect::from_origin_and_size(
                DeviceIntPoint::new(position.x, position.y),
                to_size(self.window.outer_size()),
            ),
        }));
    }

    /// Apply the theme from the settings, or from the system.
    pub fn update_theme(&mut self, profile: &Profile) {
        self.palette = palette_for(profile, &self.window);
        theme::apply(&self.egui.egui_ctx, &self.palette);
        for tab in &self.tabs {
            tab.webview.notify_theme_change(self.page_theme());
        }
        self.redraw();
    }

    fn page_theme(&self) -> Theme {
        if self.palette.dark {
            Theme::Dark
        } else {
            Theme::Light
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.ui.fullscreen
    }

    pub fn set_fullscreen(&mut self, fullscreen: bool) {
        self.ui.fullscreen = fullscreen;
        // The hint on how to leave has served its purpose.
        self.ui.clear_toast();
        let mode = fullscreen.then_some(Fullscreen::Borderless(None));
        self.window.set_fullscreen(mode);
        self.redraw();
    }

    pub fn focus(&self) {
        self.window.set_minimized(false);
        self.window.focus_window();
    }
}

impl Drop for BrowserWindow {
    fn drop(&mut self) {
        if self.window_context.make_current().is_ok() {
            self.egui.destroy();
        }
    }
}

/// Draw the page into the interface's background.
fn show_page(
    ui: &egui::Context,
    webview: &WebView,
    context: &Rc<OffscreenRenderingContext>,
    content: Rect,
    changed: &mut bool,
) {
    let scale = ui.pixels_per_point();
    let min = (content.min.to_vec2() * scale).round();
    let max = (content.max.to_vec2() * scale).round();
    let size = PhysicalSize::new(
        (max.x - min.x).max(1.0) as u32,
        (max.y - min.y).max(1.0) as u32,
    );
    let current = webview.size();
    if (current.width as u32, current.height as u32) != (size.width, size.height) {
        webview.resize(size);
        *changed = true;
    }
    if std::mem::take(changed) {
        webview.paint();
    }
    let Some(copy_to_window) = context.render_to_parent_callback() else {
        return;
    };
    ui.layer_painter(LayerId::background()).add(PaintCallback {
        rect: content,
        callback: Arc::new(CallbackFn::new(move |info, painter| {
            let clip = info.viewport_in_pixels();
            let target = euclid::default::Rect::new(
                Point2D::new(clip.left_px, clip.from_bottom_px),
                Size2D::new(clip.width_px, clip.height_px),
            );
            copy_to_window(painter.gl(), target);
        })),
    });
}

fn palette_for(profile: &Profile, window: &Window) -> Palette {
    let choice: ThemeChoice = profile.settings.theme;
    let system_is_dark = window.theme() == Some(winit::window::Theme::Dark);
    theme::palette(choice, system_is_dark, profile.is_incognito())
}
