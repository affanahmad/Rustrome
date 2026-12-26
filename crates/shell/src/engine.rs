//! The connection to Servo.
//!
//! Servo reports what happens through delegate callbacks, some of which run while one of
//! our own calls into Servo is still on the stack. The delegate here therefore does no work
//! of its own. It puts an [`EngineEvent`] in a queue that the application empties later,
//! when it has exclusive access to its state again.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use embedder_traits::user_contents::UserStyleSheet;
use rustrome_core::settings::Settings;
use servo::protocol_handler::ProtocolRegistry;
use servo::{
    AllowOrDenyRequest, AuthenticationRequest, ConsoleLogLevel, CreateNewWebViewRequest, Cursor,
    EmbedderControl, EmbedderControlId, EventLoopWaker, InputEventId, InputEventResult, LoadStatus,
    NavigationRequest, Notification, Opts, PermissionRequest, PrefValue, Preferences,
    ScreenGeometry, Servo, ServoBuilder, ServoDelegate, ServoError, UserAgentPlatform,
    UserContentManager, UserScript, WebView, WebViewDelegate, WebViewId,
};
use url::Url;

use crate::protocol::{InternalProtocol, SourceStore};

/// Web platform features that Servo implements but keeps off by default for now.
const EXPERIMENTAL_FEATURES: &[&str] = &[
    "dom_async_clipboard_enabled",
    "dom_entries_api_enabled",
    "dom_exec_command_enabled",
    "dom_fontface_enabled",
    "dom_geolocation_enabled",
    "dom_indexeddb_enabled",
    "dom_intersection_observer_enabled",
    "dom_notification_enabled",
    "dom_offscreen_canvas_enabled",
    "dom_permissions_enabled",
    "dom_sanitizer_enabled",
    "dom_storage_manager_api_enabled",
    "dom_webgl2_enabled",
    "dom_webgpu_enabled",
    "layout_css_aspect_ratio_enabled",
    "layout_css_backdrop_filter_enabled",
    "layout_css_columns_enabled",
    "layout_css_container_queries_enabled",
    "layout_css_ellipse_corners_enabled",
    "layout_css_font_variations_enabled",
    "layout_css_writing_mode_enabled",
];

pub enum EngineEvent {
    FrameReady,
    UrlChanged(Url),
    TitleChanged(Option<String>),
    LoadStatusChanged(LoadStatus),
    HistoryChanged,
    FaviconChanged,
    StatusTextChanged,
    AnimatingChanged,
    CursorChanged,
    FullscreenChanged(bool),
    Navigation(NavigationRequest),
    NewTab(CreateNewWebViewRequest),
    Closed,
    Crashed(String),
    Control(Box<EmbedderControl>),
    ControlHidden(EmbedderControlId),
    Permission(PermissionRequest),
    Authentication(AuthenticationRequest),
    Console(ConsoleLogLevel, String),
    Notification(Notification),
    InputHandled(InputEventId, InputEventResult),
}

#[derive(Default)]
pub struct EventQueue {
    web: RefCell<VecDeque<(WebViewId, EngineEvent)>>,
    failed: Cell<bool>,
}

impl EventQueue {
    pub fn pop(&self) -> Option<(WebViewId, EngineEvent)> {
        self.web.borrow_mut().pop_front()
    }

    /// Whether Servo has stopped working altogether.
    pub fn has_failed(&self) -> bool {
        self.failed.get()
    }

    fn push(&self, webview: &WebView, event: EngineEvent) {
        self.web.borrow_mut().push_back((webview.id(), event));
    }
}

/// Receives callbacks for all the tabs of one window.
pub struct Delegate {
    queue: Rc<EventQueue>,
    pub geometry: Cell<Option<ScreenGeometry>>,
}

impl Delegate {
    pub fn new(queue: Rc<EventQueue>) -> Rc<Self> {
        Rc::new(Self {
            queue,
            geometry: Cell::new(None),
        })
    }
}

impl WebViewDelegate for Delegate {
    fn screen_geometry(&self, _: WebView) -> Option<ScreenGeometry> {
        self.geometry.get()
    }
    fn notify_url_changed(&self, webview: WebView, url: Url) {
        self.queue.push(&webview, EngineEvent::UrlChanged(url));
    }
    fn notify_page_title_changed(&self, webview: WebView, title: Option<String>) {
        self.queue.push(&webview, EngineEvent::TitleChanged(title));
    }
    fn notify_status_text_changed(&self, webview: WebView, _: Option<String>) {
        self.queue.push(&webview, EngineEvent::StatusTextChanged);
    }
    fn notify_animating_changed(&self, webview: WebView, _: bool) {
        self.queue.push(&webview, EngineEvent::AnimatingChanged);
    }
    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        self.queue
            .push(&webview, EngineEvent::LoadStatusChanged(status));
    }
    fn notify_cursor_changed(&self, webview: WebView, _: Cursor) {
        self.queue.push(&webview, EngineEvent::CursorChanged);
    }
    fn notify_favicon_changed(&self, webview: WebView) {
        self.queue.push(&webview, EngineEvent::FaviconChanged);
    }
    fn notify_new_frame_ready(&self, webview: WebView) {
        self.queue.push(&webview, EngineEvent::FrameReady);
    }
    fn notify_history_changed(&self, webview: WebView, _: Vec<Url>, _: usize) {
        self.queue.push(&webview, EngineEvent::HistoryChanged);
    }
    fn notify_closed(&self, webview: WebView) {
        self.queue.push(&webview, EngineEvent::Closed);
    }
    fn notify_input_event_handled(
        &self,
        webview: WebView,
        id: InputEventId,
        result: InputEventResult,
    ) {
        self.queue
            .push(&webview, EngineEvent::InputHandled(id, result));
    }
    fn notify_crashed(&self, webview: WebView, reason: String, _: Option<String>) {
        self.queue.push(&webview, EngineEvent::Crashed(reason));
    }
    fn notify_fullscreen_state_changed(&self, webview: WebView, fullscreen: bool) {
        self.queue
            .push(&webview, EngineEvent::FullscreenChanged(fullscreen));
    }
    fn request_navigation(&self, webview: WebView, request: NavigationRequest) {
        self.queue.push(&webview, EngineEvent::Navigation(request));
    }
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        self.queue.push(&parent, EngineEvent::NewTab(request));
    }
    fn request_permission(&self, webview: WebView, request: PermissionRequest) {
        self.queue.push(&webview, EngineEvent::Permission(request));
    }
    fn request_authentication(&self, webview: WebView, request: AuthenticationRequest) {
        self.queue
            .push(&webview, EngineEvent::Authentication(request));
    }
    fn show_embedder_control(&self, webview: WebView, control: EmbedderControl) {
        self.queue
            .push(&webview, EngineEvent::Control(Box::new(control)));
    }
    fn hide_embedder_control(&self, webview: WebView, id: EmbedderControlId) {
        self.queue.push(&webview, EngineEvent::ControlHidden(id));
    }
    fn show_notification(&self, webview: WebView, notification: Notification) {
        self.queue
            .push(&webview, EngineEvent::Notification(notification));
    }
    fn show_console_message(&self, webview: WebView, level: ConsoleLogLevel, message: String) {
        self.queue
            .push(&webview, EngineEvent::Console(level, message));
    }
}

struct GlobalDelegate {
    queue: Rc<EventQueue>,
}

impl ServoDelegate for GlobalDelegate {
    fn notify_error(&self, error: ServoError) {
        log::error!("Servo reported an error: {error:?}");
        if matches!(error, ServoError::LostConnectionWithBackend) {
            self.queue.failed.set(true);
        }
    }
    fn notify_devtools_server_started(&self, port: u16, _token: String) {
        log::warn!("Developer tools server listening on 127.0.0.1:{port}");
    }
    fn request_devtools_connection(&self, request: AllowOrDenyRequest) {
        // The server only listens on the loopback interface, and only after the user has
        // turned it on in settings.
        request.allow();
    }
}

pub struct EngineConfig<'a> {
    /// Where cookies and site data are kept. `None` keeps them in memory only.
    pub storage: Option<PathBuf>,
    pub certificate_file: Option<&'a Path>,
    pub settings: &'a Settings,
    pub headless: bool,
}

pub struct Engine {
    pub servo: Servo,
    pub queue: Rc<EventQueue>,
    pub user_content: Rc<UserContentManager>,
    pub sources: SourceStore,
    pub user_agent: String,
}

impl Engine {
    pub fn start(config: EngineConfig<'_>, waker: Box<dyn EventLoopWaker>) -> Self {
        let user_agent = UserAgentPlatform::default().to_user_agent_string();
        let mut preferences = Preferences {
            user_agent: user_agent.clone(),
            devtools_server_enabled: config.settings.devtools_server && !config.headless,
            devtools_server_listen_address: "127.0.0.1:6080".into(),
            ..Preferences::default()
        };
        if config.settings.experimental_features {
            for name in EXPERIMENTAL_FEATURES {
                preferences.set_value(name, PrefValue::Bool(true));
            }
        }
        let opts = Opts {
            // A crash in one page must not take the whole browser down.
            hard_fail: false,
            temporary_storage: config.storage.is_none(),
            config_dir: config.storage,
            certificate_path: config
                .certificate_file
                .map(|path| path.to_string_lossy().into_owned()),
            ..Opts::default()
        };

        let sources = SourceStore::default();
        let mut protocols = ProtocolRegistry::default();
        if let Err(error) = protocols.register(
            rustrome_core::internal::SCHEME,
            InternalProtocol::new(sources.clone()),
        ) {
            log::error!("Could not register the internal protocol: {error:?}");
        }

        let servo = ServoBuilder::default()
            .opts(opts)
            .preferences(preferences)
            .protocol_registry(protocols)
            .event_loop_waker(waker)
            .build();
        servo.setup_logging();

        let queue = Rc::new(EventQueue::default());
        servo.set_delegate(Rc::new(GlobalDelegate {
            queue: queue.clone(),
        }));
        let user_content = Rc::new(UserContentManager::new(&servo));
        for script in [
            include_str!("scripts/downloads.js"),
            include_str!("scripts/select.js"),
        ] {
            user_content.add_script(Rc::new(UserScript::new(script.into(), None)));
        }
        // In the dark theme, Servo would give light text to pages that never said they support
        // it, on a canvas that stays white. The page's own `color-scheme` overrides this rule.
        let address = Url::parse("rustrome://styles/").expect("the address is valid");
        let style = ":root { color-scheme: light }".to_owned();
        user_content.add_stylesheet(Rc::new(UserStyleSheet::new(style, address)));
        Self {
            servo,
            queue,
            user_content,
            sources,
            user_agent,
        }
    }

    /// Let Servo do its pending work, which fills the event queue.
    pub fn spin(&self) {
        self.servo.spin_event_loop();
    }
}
