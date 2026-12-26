//! The running browser: its windows, its profile, and everything commands and pages do.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use rustrome_core::downloads::{self, DownloadRequest, DownloadState, Downloads};
use rustrome_core::history::History;
use rustrome_core::internal::{self, InternalPage};
use rustrome_core::omnibox;
use rustrome_core::profile::{Profile, ProfileLock};
use rustrome_core::session::{ClosedTabs, Session, SessionTab, SessionWindow};
use rustrome_core::settings::Startup;
use rustrome_core::site::site_key;
use rustrome_core::zoom;
use serde_json::json;
use servo::{
    CookieSource, CreateNewWebViewRequest, EmbedderControl, EventLoopWaker, FilePicker, JSValue,
    LoadStatus, NavigationRequest, PermissionRequest, RenderingContext, RgbaImage, StorageType,
    WebViewId,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::WindowId;

use crate::command::{ClearData, Command, OpenIn};
use crate::dialogs::{self, Dialog};
use crate::engine::{Engine, EngineEvent};
use crate::tab::{ConsoleKind, Failure, Tab, describe_value};
use crate::ui::{FindBar, Tooltip, console::ConsolePanel};
use crate::window::BrowserWindow;
use crate::{headless, platform};

const SESSION_SAVE_INTERVAL: Duration = Duration::from_secs(3);

/// Schemes that pages may lead to inside the browser. Anything else is for other programs.
const WEB_SCHEMES: &[&str] = &[
    "http",
    "https",
    "about",
    "data",
    "blob",
    "file",
    "javascript",
];

/// Messages from other threads to the main one.
pub enum UserEvent {
    /// Servo has something to do.
    Wake,
    Redraw(WindowId, Duration),
    DownloadsChanged,
    /// Another launch of Rustrome asked for something to be opened.
    Message(String),
    FilesPicked(u64, Option<Vec<PathBuf>>),
    ScreenshotSaved(WindowId, Result<PathBuf, String>),
}

/// Wakes the event loop for Servo. Wakes that arrive before it gets there are one wake.
#[derive(Clone)]
pub struct Waker {
    proxy: EventLoopProxy<UserEvent>,
    pending: Arc<AtomicBool>,
}

impl Waker {
    pub fn new(proxy: EventLoopProxy<UserEvent>) -> Self {
        Self {
            proxy,
            pending: Arc::default(),
        }
    }
}

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }

    fn wake(&self) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.proxy.send_event(UserEvent::Wake);
        }
    }
}

/// How this process was started, for as far as new processes should inherit it.
#[derive(Clone, Default)]
pub struct Launch {
    pub user_data_dir: Option<PathBuf>,
    pub certificate_file: Option<PathBuf>,
    pub window_size: (u32, u32),
}

/// Answers that arrive while Servo is running, when the application's state is out of reach.
enum Answer {
    Loaded {
        tab: WebViewId,
        url: Url,
        content_type: String,
        failure: String,
        reason: String,
    },
    Found {
        tab: WebViewId,
        query: String,
        current: usize,
        count: usize,
    },
    Evaluated(WebViewId, ConsoleKind, String),
    Source(WebViewId, Url, String),
    Screenshot(WebViewId, Box<RgbaImage>),
    Failed(WebViewId, &'static str),
}

type Answers = Rc<RefCell<VecDeque<Answer>>>;

/// What a file dialog on screen was opened for.
enum FilePurpose {
    Upload(FilePicker),
    SaveDownload(DownloadRequest),
    DownloadDirectory,
}

pub struct App {
    // Fields are dropped in this order, and tabs have to go before the engine does.
    windows: Vec<BrowserWindow>,
    files: HashMap<u64, FilePurpose>,
    engine: Engine,
    profile: Profile,
    _lock: Option<ProfileLock>,
    downloads: Downloads,
    closed_tabs: ClosedTabs,
    answers: Answers,
    launch: Launch,
    /// What to open once the event loop is ready for windows.
    startup: Option<(Vec<Url>, Session)>,
    proxy: EventLoopProxy<UserEvent>,
    waker: Waker,
    redraws: HashMap<WindowId, Instant>,
    last_window: Option<WindowId>,
    last_file_id: u64,
    session_changed: bool,
    session_saved: Instant,
    error: Option<String>,
}

impl App {
    pub fn new(
        engine: Engine,
        profile: Profile,
        lock: Option<ProfileLock>,
        launch: Launch,
        addresses: Vec<Url>,
        proxy: EventLoopProxy<UserEvent>,
        waker: Waker,
    ) -> Self {
        let session = if profile.settings.startup == Startup::ContinueSession {
            profile.load_session()
        } else {
            Session::default()
        };
        let downloads_proxy = proxy.clone();
        let downloads = Downloads::new(
            profile.load_downloads(),
            Arc::new(move || {
                let _ = downloads_proxy.send_event(UserEvent::DownloadsChanged);
            }),
        );
        Self {
            windows: Vec::new(),
            files: HashMap::new(),
            engine,
            profile,
            _lock: lock,
            downloads,
            closed_tabs: ClosedTabs::default(),
            answers: Answers::default(),
            launch,
            startup: Some((addresses, session)),
            proxy,
            waker,
            redraws: HashMap::new(),
            last_window: None,
            last_file_id: 0,
            session_changed: false,
            session_saved: Instant::now(),
            error: None,
        }
    }

    /// Finish everything in progress and write what has to be kept.
    pub fn shut_down(mut self) -> Result<(), String> {
        for item in self.downloads.items() {
            self.downloads.cancel(item.id);
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        while self.downloads.active_count() > 0 && Instant::now() < deadline {
            self.downloads.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        self.profile.save_downloads(self.downloads.items());
        self.profile.save_settings();
        if !self.profile.is_incognito() {
            self.engine
                .servo
                .network_manager()
                .store_http_cache_to_disk();
        }
        self.error.take().map_or(Ok(()), Err)
    }

    fn window_index(&self, id: WindowId) -> Option<usize> {
        self.windows.iter().position(|window| window.id() == id)
    }

    fn find_tab(&self, id: WebViewId) -> Option<(usize, usize)> {
        self.windows
            .iter()
            .enumerate()
            .find_map(|(window, candidate)| Some((window, candidate.position(id)?)))
    }

    fn open_window(&mut self, event_loop: &ActiveEventLoop, tabs: &[SessionTab], active: usize) {
        let proxy = self.proxy.clone();
        let window = BrowserWindow::new(
            event_loop,
            &self.engine,
            &self.profile,
            self.launch.window_size,
            Box::new(move |window, delay| {
                let _ = proxy.send_event(UserEvent::Redraw(window, delay));
            }),
        );
        let mut window = match window {
            Ok(window) => window,
            Err(error) => {
                log::error!("{error}");
                if self.windows.is_empty() {
                    self.error = Some(error);
                    event_loop.exit();
                }
                return;
            }
        };
        for (index, saved) in tabs.iter().enumerate() {
            let mut tab = window.create_tab(&self.engine, saved.url.clone());
            tab.pinned = saved.pinned;
            tab.title = saved.title.clone();
            window.insert_tab(tab, index, false);
        }
        window.activate(active.min(tabs.len().saturating_sub(1)));
        if window.active_tab().internal_page() == Some(InternalPage::NewTab) {
            window.ui.omnibox.focus();
        }
        self.last_window = Some(window.id());
        self.windows.push(window);
        self.session_changed = true;
    }

    fn start(&mut self, event_loop: &ActiveEventLoop) {
        let Some((addresses, session)) = self.startup.take() else {
            return;
        };
        for window in session
            .windows
            .iter()
            .filter(|window| !window.tabs.is_empty())
        {
            self.open_window(event_loop, &window.tabs, window.active);
        }
        if self.windows.is_empty() {
            let first = match self.profile.settings.startup {
                Startup::HomePage if addresses.is_empty() => self.home_page(),
                _ => InternalPage::NewTab.url(),
            };
            let addresses = if addresses.is_empty() {
                vec![first]
            } else {
                addresses
            };
            let tabs: Vec<_> = addresses.into_iter().map(session_tab).collect();
            self.open_window(event_loop, &tabs, 0);
        } else {
            for address in addresses {
                self.open_tab(0, address, true);
            }
        }
    }

    fn home_page(&self) -> Url {
        omnibox::resolve(
            &self.profile.settings.home_page,
            self.profile.settings.search_engine,
        )
        .map_or_else(
            || InternalPage::NewTab.url(),
            |destination| destination.url().clone(),
        )
    }

    /// Open a tab at the end, or next to the current one if it stays in the background.
    fn open_tab(&mut self, window: usize, url: Url, foreground: bool) {
        let is_new_tab = InternalPage::from_url(&url) == Some(InternalPage::NewTab);
        let window = &mut self.windows[window];
        let position = if is_new_tab {
            window.tabs.len()
        } else {
            window.active + 1
        };
        let tab = window.create_tab(&self.engine, url);
        window.insert_tab(tab, position, foreground);
        if is_new_tab && foreground {
            window.ui.omnibox.focus();
        }
        self.session_changed = true;
    }

    fn open(&mut self, event_loop: &ActiveEventLoop, window: usize, url: Url, target: OpenIn) {
        match target {
            OpenIn::CurrentTab => {
                let window = &mut self.windows[window];
                window.release_focus();
                window.active_tab_mut().load(url);
                window.redraw();
            }
            OpenIn::NewTab => self.open_tab(window, url, true),
            OpenIn::BackgroundTab => self.open_tab(window, url, false),
            OpenIn::NewWindow => self.open_window(event_loop, &[session_tab(url)], 0),
        }
    }

    fn close_tab(&mut self, window_index: usize, index: usize) {
        let window = &mut self.windows[window_index];
        if index >= window.tabs.len() {
            return;
        }
        if window.tabs.len() == 1 {
            self.close_window(window_index);
            return;
        }
        let tab = window.remove_tab(index);
        self.remember_closed(&tab, index);
        self.session_changed = true;
    }

    fn remember_closed(&mut self, tab: &Tab, position: usize) {
        if tab.internal_page() != Some(InternalPage::NewTab) && !tab.is_blank() {
            self.closed_tabs.push(tab.to_session(), position);
        }
    }

    fn close_window(&mut self, index: usize) {
        if self.windows.len() == 1 {
            // Closing the last window ends the session, which is what "continue where I
            // left off" has to restore. So it is saved while the tabs are still there.
            self.save_session();
            self.session_changed = false;
        } else {
            self.session_changed = true;
        }
        let window = self.windows.remove(index);
        for (position, tab) in window.tabs.iter().enumerate() {
            self.remember_closed(tab, position);
        }
        self.redraws.remove(&window.id());
    }

    fn save_session(&mut self) {
        let windows = self
            .windows
            .iter()
            .map(|window| SessionWindow {
                tabs: window.tabs.iter().map(Tab::to_session).collect(),
                active: window.active,
            })
            .collect();
        self.profile.save_session(&Session { windows });
        self.session_saved = Instant::now();
        self.session_changed = false;
    }

    /// Start another copy of the browser, for what does not belong in this process.
    ///
    /// Servo has one cookie jar per process, so incognito windows need one of their own.
    fn spawn(&self, incognito: bool) {
        let result = std::env::current_exe().and_then(|program| {
            let mut command = std::process::Command::new(program);
            command.arg(if incognito {
                "--incognito"
            } else {
                "--new-window"
            });
            if let Some(directory) = &self.launch.user_data_dir {
                command.arg("--user-data-dir").arg(directory);
            }
            if let Some(file) = &self.launch.certificate_file {
                command.arg("--certificate-file").arg(file);
            }
            let (width, height) = self.launch.window_size;
            command
                .arg("--window-size")
                .arg(format!("{width},{height}"));
            command.stdin(std::process::Stdio::null()).spawn()
        });
        match result {
            // Collect the exit status, so that no zombie process is left behind.
            Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
            Err(error) => log::error!("Could not start another window: {error}"),
        }
    }

    fn run_all(&mut self, event_loop: &ActiveEventLoop, window: WindowId, commands: Vec<Command>) {
        for command in commands {
            let Some(index) = self.window_index(window) else {
                return;
            };
            self.run(event_loop, index, command);
            if let Some(index) = self.window_index(window) {
                self.windows[index].redraw();
            }
        }
    }

    fn run(&mut self, event_loop: &ActiveEventLoop, index: usize, command: Command) {
        let window = &mut self.windows[index];
        match command {
            Command::Open(url, target) => self.open(event_loop, index, url, target),
            Command::OpenTyped(url, target) => {
                self.open(event_loop, index, url.clone(), target);
                if matches!(target, OpenIn::CurrentTab | OpenIn::NewTab) {
                    self.windows[index].active_tab_mut().typed_url = Some(url);
                }
            }
            Command::OpenPage(page) => self.open_page(event_loop, index, page),
            Command::LeaveSite => {
                let tab = window.active_tab_mut();
                if tab.webview.can_go_back() {
                    tab.webview.go_back(1);
                } else {
                    tab.load(InternalPage::NewTab.url());
                }
            }
            Command::AskToClearData => {
                self.open_page(event_loop, index, InternalPage::Settings);
                if let Some(window) = self.windows.get_mut(index) {
                    window.ui.pages.ask_to_clear_data();
                }
            }
            Command::NewTab => self.open_tab(index, InternalPage::NewTab.url(), true),
            Command::NewWindow if self.profile.is_incognito() => self.spawn(false),
            Command::NewIncognitoWindow if !self.profile.is_incognito() => self.spawn(true),
            Command::NewWindow | Command::NewIncognitoWindow => {
                self.open_window(event_loop, &[session_tab(InternalPage::NewTab.url())], 0);
            }
            Command::CloseWindow => self.close_window(index),
            Command::Quit => {
                self.save_session();
                self.windows.clear();
            }

            Command::ActivateTab(id) => {
                if let Some(tab) = window.position(id) {
                    window.activate(tab);
                }
            }
            Command::ActivateIndex(tab) => window.activate(tab),
            Command::ActivateLast => window.activate(window.tabs.len() - 1),
            Command::NextTab => window.activate((window.active + 1) % window.tabs.len()),
            Command::PreviousTab => {
                window.activate((window.active + window.tabs.len() - 1) % window.tabs.len());
            }
            Command::MoveTab(id, position) => {
                window.move_tab(id, position);
                self.session_changed = true;
            }
            Command::TogglePin(id) => {
                if let Some(tab) = window.position(id) {
                    let pinned = !window.tabs[tab].pinned;
                    window.tabs[tab].pinned = pinned;
                    // Pinned tabs come first, so the tab moves to where the two groups meet.
                    let count = window.tabs.iter().filter(|tab| tab.pinned).count();
                    window.move_tab(id, if pinned { count - 1 } else { count });
                    self.session_changed = true;
                }
            }
            Command::DuplicateTab(id) => {
                if let Some(position) = window.position(id) {
                    let url = window.tabs[position].url.clone();
                    let tab = window.create_tab(&self.engine, url);
                    window.insert_tab(tab, position + 1, true);
                    self.session_changed = true;
                }
            }
            Command::CloseTab(id) => {
                if let Some(tab) = window.position(id) {
                    self.close_tab(index, tab);
                }
            }
            Command::CloseActiveTab => {
                let tab = window.active;
                self.close_tab(index, tab);
            }
            Command::CloseOtherTabs(id) => {
                self.close_tabs(index, |tab, _| tab.id() != id && !tab.pinned)
            }
            Command::CloseTabsToRight(id) => {
                let from = window.position(id).unwrap_or(usize::MAX);
                self.close_tabs(index, |_, position| position > from);
            }
            Command::ReopenClosedTab => {
                if let Some((saved, position)) = self.closed_tabs.pop() {
                    let mut tab = window.create_tab(&self.engine, saved.url);
                    tab.title = saved.title;
                    tab.pinned = saved.pinned;
                    window.insert_tab(tab, position, true);
                    self.session_changed = true;
                }
            }

            Command::Back => {
                let webview = &window.active_tab().webview;
                if webview.can_go_back() {
                    webview.go_back(1);
                }
            }
            Command::Forward => {
                let webview = &window.active_tab().webview;
                if webview.can_go_forward() {
                    webview.go_forward(1);
                }
            }
            Command::Reload => reload(window.active_tab_mut()),
            Command::ReloadTab(id) => {
                if let Some(tab) = window.position(id) {
                    reload(&mut window.tabs[tab]);
                }
            }
            Command::Stop => {
                let tab = window.active_tab_mut();
                tab.webview.evaluate_javascript("window.stop()", drop);
                tab.loading = false;
            }
            Command::Home => {
                let url = self.home_page();
                self.open(event_loop, index, url, OpenIn::CurrentTab);
            }
            Command::ZoomIn => self.zoom(index, zoom::zoom_in),
            Command::ZoomOut => self.zoom(index, zoom::zoom_out),
            Command::ZoomReset => {
                let default = self.profile.settings.default_zoom;
                self.zoom(index, |_| default);
            }
            Command::ToggleFullscreen => {
                if window.is_fullscreen() {
                    window.active_tab().webview.exit_fullscreen();
                    window.set_fullscreen(false);
                } else {
                    window.set_fullscreen(true);
                    window.ui.toast("Press F11 to leave full screen");
                }
            }
            Command::Dismiss => self.dismiss(event_loop, index),

            Command::FocusOmnibox => {
                if window.is_fullscreen() {
                    window.active_tab().webview.exit_fullscreen();
                    window.set_fullscreen(false);
                }
                window.ui.omnibox.focus();
            }
            Command::Find => {
                if window.active_tab().internal_page().is_none() {
                    let find = window.ui.find.get_or_insert_with(FindBar::default);
                    find.wants_focus = true;
                }
            }
            Command::FindNext => self.find(index, 1),
            Command::FindPrevious => self.find(index, -1),
            Command::CloseFind => {
                window.ui.find = None;
                window.release_focus();
                let clear = find_script("", 0);
                window.active_tab().webview.evaluate_javascript(clear, drop);
            }

            Command::ToggleBookmark => self.toggle_bookmark(index),
            Command::ToggleBookmarksBar => {
                let settings = &mut self.profile.settings;
                settings.show_bookmarks_bar = !settings.show_bookmarks_bar;
                self.settings_changed();
            }
            Command::BookmarksChanged => {
                self.profile.save_bookmarks();
                self.redraw_all();
            }
            Command::SettingsChanged => self.settings_changed(),

            Command::ViewSource => self.view_source(index),
            Command::ToggleConsole => {
                window.ui.console = match window.ui.console {
                    Some(_) => None,
                    None => Some(ConsolePanel::default()),
                };
                window.release_focus();
            }
            Command::Evaluate(script) => self.evaluate(index, script),
            Command::TakeScreenshot => self.take_screenshot(index),

            Command::Download {
                url,
                name,
                choose_path,
            } => {
                self.start_download(index, url, name, choose_path);
            }
            Command::CancelDownload(id) => self.downloads.cancel(id),
            Command::RetryDownload(id) => {
                let item = self.downloads.items().iter().find(|item| item.id == id);
                if let Some(url) = item.and_then(|item| Url::parse(&item.url).ok()) {
                    self.downloads.remove(id);
                    self.start_download(index, url, None, false);
                }
            }
            Command::RemoveDownload(id) => {
                self.downloads.remove(id);
                self.profile.save_downloads(self.downloads.items());
            }
            Command::ClearDownloads => {
                self.downloads.clear_finished();
                self.profile.save_downloads(self.downloads.items());
            }
            Command::OpenFile(path) => platform::open_externally(&path.to_string_lossy()),
            Command::ShowInFolder(path) => platform::show_in_folder(&path),
            Command::ChooseDownloadDirectory => {
                let dialog = rfd::AsyncFileDialog::new()
                    .set_title("Save downloads in")
                    .set_directory(self.download_directory())
                    .set_parent(self.windows[index].native());
                let picked = dialog.pick_folder();
                self.wait_for_files(FilePurpose::DownloadDirectory, async move {
                    picked.await.map(|folder| vec![folder.path().to_owned()])
                });
            }

            Command::CopyText(text) => {
                window.egui_context().copy_text(text);
            }
            Command::DeleteVisit(id) => {
                if let Err(error) = self.profile.history.delete_visit(id) {
                    log::error!("Could not change history: {error}");
                }
                self.history_changed();
            }
            Command::ClearData(what) => self.clear_data(index, what),
        }
    }

    /// Open one of our own pages, in the tab that already shows it if there is one.
    fn open_page(&mut self, event_loop: &ActiveEventLoop, index: usize, page: InternalPage) {
        let window = &mut self.windows[index];
        if let Some(tab) = window
            .tabs
            .iter()
            .position(|tab| tab.internal_page() == Some(page))
        {
            window.activate(tab);
            return;
        }
        let on_empty_tab = window.active_tab().internal_page() == Some(InternalPage::NewTab);
        let target = if on_empty_tab {
            OpenIn::CurrentTab
        } else {
            OpenIn::NewTab
        };
        self.open(event_loop, index, page.url(), target);
    }

    fn close_tabs(&mut self, index: usize, condition: impl Fn(&Tab, usize) -> bool) {
        let tabs = &self.windows[index].tabs;
        let doomed: Vec<_> = tabs
            .iter()
            .enumerate()
            .filter(|(position, tab)| condition(tab, *position))
            .map(|(position, _)| position)
            .collect();
        for position in doomed.into_iter().rev() {
            self.close_tab(index, position);
        }
    }

    fn dismiss(&mut self, event_loop: &ActiveEventLoop, index: usize) {
        let window = &mut self.windows[index];
        // Not an answer to remember, so the site may ask again another time.
        let dialogs = &mut window.active_tab_mut().dialogs;
        if let Some(Dialog::Permission { .. }) = dialogs.front()
            && let Some(Dialog::Permission { request, .. }) = dialogs.pop_front()
        {
            request.deny();
            return;
        }
        if window.is_fullscreen() {
            window.active_tab().webview.exit_fullscreen();
            window.set_fullscreen(false);
        } else if window.ui.find.is_some() {
            self.run(event_loop, index, Command::CloseFind);
        } else if window.active_tab().loading {
            self.run(event_loop, index, Command::Stop);
        }
    }

    fn zoom(&mut self, index: usize, change: impl FnOnce(f32) -> f32) {
        let tab = self.windows[index].active_tab();
        if tab.internal_page().is_some() {
            return;
        }
        let url = tab.url.clone();
        let level = change(tab.webview.page_zoom());
        tab.webview.set_page_zoom(level);
        self.profile.settings.set_zoom_for(&url, level);
        self.windows[index]
            .ui
            .toast(format!("Zoom: {}", zoom::percent(level)));
        self.settings_changed();
    }

    fn settings_changed(&mut self) {
        self.profile.save_settings();
        for window in &mut self.windows {
            window.update_theme(&self.profile);
            for tab in &window.tabs {
                apply_zoom(tab, &self.profile);
            }
        }
    }

    fn history_changed(&mut self) {
        for window in &mut self.windows {
            window.ui.pages.refresh();
            window.redraw();
        }
    }

    fn redraw_all(&self) {
        for window in &self.windows {
            window.redraw();
        }
    }

    fn toggle_bookmark(&mut self, index: usize) {
        let window = &mut self.windows[index];
        let tab = window.active_tab();
        if self.profile.is_incognito() {
            window
                .ui
                .toast("Bookmarks can only be changed in a regular window");
            return;
        }
        if tab.internal_page() == Some(InternalPage::NewTab) || tab.is_blank() {
            return;
        }
        let (title, url) = (tab.display_title(), tab.url.clone());
        if self.profile.bookmarks.contains(&url) {
            self.profile.bookmarks.remove_url(&url);
            window.ui.toast("Bookmark removed");
        } else {
            self.profile.bookmarks.add(&title, url);
            window.ui.toast("Bookmark added");
        }
        self.profile.save_bookmarks();
        self.redraw_all();
    }

    fn find(&mut self, index: usize, step: i32) {
        let window = &mut self.windows[index];
        let tab = window.active_tab();
        let Some(find) = &window.ui.find else {
            // F3 without a find bar opens it.
            if tab.internal_page().is_none() {
                window.ui.find = Some(FindBar {
                    wants_focus: true,
                    ..FindBar::default()
                });
            }
            return;
        };
        let (id, query, answers) = (tab.id(), find.query.clone(), self.answers.clone());
        let script = find_script(&query, step);
        tab.webview.evaluate_javascript(script, move |result| {
            let Ok(JSValue::Array(numbers)) = result else {
                return;
            };
            let number = |index: usize| match numbers.get(index) {
                Some(JSValue::Number(number)) => *number as usize,
                _ => 0,
            };
            answers.borrow_mut().push_back(Answer::Found {
                tab: id,
                query,
                current: number(0),
                count: number(1),
            });
        });
    }

    fn evaluate(&mut self, index: usize, script: String) {
        let tab = self.windows[index].active_tab_mut();
        tab.console.push(ConsoleKind::Input, script.clone());
        let (id, answers) = (tab.id(), self.answers.clone());
        tab.webview.evaluate_javascript(script, move |result| {
            let (kind, text) = match result {
                Ok(value) => (ConsoleKind::Result, describe_value(&value)),
                // Servo puts exceptions in the console by itself.
                Err(servo::JavaScriptEvaluationError::EvaluationFailure(Some(_))) => return,
                Err(error) => (ConsoleKind::Error, describe_script_error(&error)),
            };
            answers
                .borrow_mut()
                .push_back(Answer::Evaluated(id, kind, text));
        });
    }

    fn view_source(&mut self, index: usize) {
        let tab = self.windows[index].active_tab();
        if tab.internal_page().is_some() {
            return;
        }
        let (id, url, answers) = (tab.id(), tab.url.clone(), self.answers.clone());
        let script = include_str!("scripts/source.js");
        tab.webview.evaluate_javascript(script, move |result| {
            answers.borrow_mut().push_back(match result {
                Ok(JSValue::String(source)) => Answer::Source(id, url, source),
                _ => Answer::Failed(id, "The source of this page is not available"),
            });
        });
    }

    fn take_screenshot(&mut self, index: usize) {
        let tab = self.windows[index].active_tab();
        if tab.internal_page().is_some() {
            self.windows[index]
                .ui
                .toast("Only web pages can be saved as a screenshot");
            return;
        }
        let (id, answers) = (tab.id(), self.answers.clone());
        tab.webview.take_screenshot(None, move |result| {
            answers.borrow_mut().push_back(match result {
                Ok(image) => Answer::Screenshot(id, Box::new(image)),
                Err(_) => Answer::Failed(id, "The screenshot could not be taken"),
            });
        });
    }

    fn clear_data(&mut self, index: usize, what: ClearData) {
        if let Some(range) = what.history {
            let since = range.map_or(i64::MIN, |seconds| rustrome_core::now() - seconds);
            if let Err(error) = self.profile.history.clear_since(since) {
                log::error!("Could not clear history: {error}");
            }
            self.closed_tabs.clear();
            self.history_changed();
        }
        if what.cookies {
            let manager = self.engine.servo.site_data_manager();
            manager.clear_cookies(None);
            let storage = StorageType::all() - StorageType::Cookies;
            let sites = manager.site_data(storage);
            let names: Vec<_> = sites.iter().map(|site| site.name()).collect();
            let names: Vec<_> = names.iter().map(String::as_str).collect();
            manager.clear_site_data(&names, storage);
        }
        if what.cache {
            self.engine.servo.network_manager().clear_cache();
        }
        self.windows[index].ui.toast("Browsing data cleared");
    }

    fn download_directory(&self) -> PathBuf {
        let chosen = self.profile.settings.download_directory.clone();
        chosen.unwrap_or_else(platform::default_download_directory)
    }

    fn start_download(&mut self, index: usize, url: Url, name: Option<String>, choose_path: bool) {
        let directory = self.download_directory();
        let window = &mut self.windows[index];
        let tab = window.active_tab();
        let cookies = matches!(url.scheme(), "http" | "https")
            .then(|| {
                let manager = self.engine.servo.site_data_manager();
                let cookies = manager.cookies_for_url(url.clone(), CookieSource::HTTP);
                let pairs: Vec<_> = cookies
                    .iter()
                    .map(|cookie| format!("{}={}", cookie.name(), cookie.value()))
                    .collect();
                pairs.join("; ")
            })
            .filter(|cookies| !cookies.is_empty());
        let request = DownloadRequest {
            referrer: matches!(tab.url.scheme(), "http" | "https").then(|| tab.url.clone()),
            cookies,
            user_agent: self.engine.user_agent.clone(),
            suggested_name: name.filter(|name| !name.is_empty()),
            destination: None,
            url,
        };
        if choose_path || self.profile.settings.ask_where_to_save {
            let name = downloads::file_name(None, request.suggested_name.as_deref(), &request.url);
            let picked = rfd::AsyncFileDialog::new()
                .set_title("Save as")
                .set_file_name(name)
                .set_directory(directory)
                .set_parent(window.native())
                .save_file();
            self.wait_for_files(FilePurpose::SaveDownload(request), async move {
                picked.await.map(|file| vec![file.path().to_owned()])
            });
            return;
        }
        let name = downloads::file_name(None, request.suggested_name.as_deref(), &request.url);
        window.ui.toast(format!("Downloading {name}"));
        self.downloads.start(request, &directory);
        self.redraw_all();
    }

    /// Wait for a file dialog on another thread, while the browser keeps running.
    fn wait_for_files(
        &mut self,
        purpose: FilePurpose,
        files: impl Future<Output = Option<Vec<PathBuf>>> + Send + 'static,
    ) {
        self.last_file_id += 1;
        let id = self.last_file_id;
        self.files.insert(id, purpose);
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let files = pollster::block_on(files);
            let _ = proxy.send_event(UserEvent::FilesPicked(id, files));
        });
    }

    fn files_picked(&mut self, id: u64, files: Option<Vec<PathBuf>>) {
        match (self.files.remove(&id), files) {
            (Some(FilePurpose::Upload(mut picker)), Some(files)) => {
                picker.select(&files);
                picker.submit();
            }
            (Some(FilePurpose::Upload(picker)), None) => picker.dismiss(),
            (Some(FilePurpose::SaveDownload(mut request)), Some(files)) => {
                request.destination = files.into_iter().next();
                let directory = self.download_directory();
                self.downloads.start(request, &directory);
            }
            (Some(FilePurpose::DownloadDirectory), Some(files)) => {
                self.profile.settings.download_directory = files.into_iter().next();
                self.settings_changed();
            }
            _ => {}
        }
        self.redraw_all();
    }

    fn pick_upload(&mut self, window: usize, picker: FilePicker) {
        let extensions: Vec<_> = picker
            .filter_patterns()
            .iter()
            .map(|pattern| pattern.0.trim_start_matches('.').to_owned())
            .collect();
        let mut dialog = rfd::AsyncFileDialog::new().set_parent(self.windows[window].native());
        if !extensions.is_empty() && !picker.select_directory() {
            dialog = dialog
                .add_filter("Accepted files", &extensions)
                .add_filter("All files", &["*"]);
        }
        let multiple = picker.allow_select_multiple();
        let folders = picker.select_directory();
        let paths = |files: Vec<rfd::FileHandle>| -> Vec<PathBuf> {
            files.iter().map(|file| file.path().to_owned()).collect()
        };
        let purpose = FilePurpose::Upload(picker);
        // The dialog has to be made on this thread, but its answer can be awaited on another.
        if folders {
            let picked = dialog.pick_folder();
            self.wait_for_files(purpose, async move {
                picked.await.map(|folder| paths(vec![folder]))
            });
        } else if multiple {
            let picked = dialog.pick_files();
            self.wait_for_files(purpose, async move { picked.await.map(paths) });
        } else {
            let picked = dialog.pick_file();
            self.wait_for_files(purpose, async move {
                picked.await.map(|file| paths(vec![file]))
            });
        }
    }

    fn downloads_changed(&mut self) {
        let ended = self.downloads.poll();
        if let Some(index) = self.last_window.and_then(|id| self.window_index(id)) {
            for item in &ended {
                let name = item.file_name();
                match &item.state {
                    DownloadState::Complete => {
                        self.windows[index].ui.toast(format!("Downloaded {name}"));
                    }
                    DownloadState::Failed(reason) => {
                        self.windows[index]
                            .ui
                            .toast(format!("Could not download {name}: {reason}"));
                    }
                    _ => {}
                }
            }
        }
        if !ended.is_empty() {
            self.profile.save_downloads(self.downloads.items());
        }
        self.redraw_all();
    }

    fn receive_message(&mut self, event_loop: &ActiveEventLoop, message: &str) {
        let Some((addresses, new_window)) = parse_message(message) else {
            log::warn!("Another process sent a message that makes no sense");
            return;
        };
        let window = self.last_window.and_then(|id| self.window_index(id));
        match window {
            Some(index) if !new_window && !addresses.is_empty() => {
                for address in addresses {
                    self.open_tab(index, address, true);
                }
                self.windows[index].focus();
            }
            _ => {
                let addresses = if addresses.is_empty() {
                    vec![InternalPage::NewTab.url()]
                } else {
                    addresses
                };
                let tabs: Vec<_> = addresses.into_iter().map(session_tab).collect();
                self.open_window(event_loop, &tabs, 0);
            }
        }
    }

    /// Let Servo work, and deal with everything it reports.
    fn spin(&mut self, event_loop: &ActiveEventLoop) {
        self.engine.spin();
        self.drain(event_loop);
        if self.engine.queue.has_failed() && self.error.is_none() {
            self.error = Some("the browser engine stopped unexpectedly".into());
            self.save_session();
            self.windows.clear();
        }
    }

    fn drain(&mut self, event_loop: &ActiveEventLoop) {
        loop {
            while let Some((id, event)) = self.engine.queue.pop() {
                self.handle_engine_event(event_loop, id, event);
            }
            let answer = self.answers.borrow_mut().pop_front();
            match answer {
                Some(answer) => self.handle_answer(answer),
                None => return,
            }
        }
    }

    fn handle_engine_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        id: WebViewId,
        event: EngineEvent,
    ) {
        // Events can arrive after their tab was closed. Dropping a request then gives it
        // the default answer.
        let Some((index, position)) = self.find_tab(id) else {
            return;
        };
        let window = &mut self.windows[index];
        let is_active = position == window.active;
        let tab = &mut window.tabs[position];
        match event {
            EngineEvent::FrameReady => {
                if is_active {
                    window.page_ready();
                }
                return;
            }
            EngineEvent::InputHandled(event, result) => {
                if let Some(command) = window.input_handled(event, result) {
                    self.run(event_loop, index, command);
                    if let Some(window) = self.windows.get(index) {
                        window.redraw();
                    }
                }
                return;
            }
            EngineEvent::CursorChanged
            | EngineEvent::HistoryChanged
            | EngineEvent::StatusTextChanged => {}
            EngineEvent::AnimatingChanged => return,
            EngineEvent::UrlChanged(url) => self.url_changed(index, position, url),
            EngineEvent::TitleChanged(title) => {
                tab.title = title.unwrap_or_default();
                // While a page loads, its title can arrive before its address does, and would
                // be saved for the previous page.
                if !tab.loading {
                    save_title(tab, &self.profile);
                }
            }
            EngineEvent::LoadStatusChanged(status) => {
                tab.update_load_status(status);
                if status == LoadStatus::Complete {
                    tab.title = tab.webview.page_title().unwrap_or_default();
                    save_title(tab, &self.profile);
                    self.inspect_page(index, position);
                }
            }
            EngineEvent::FaviconChanged => {
                let context = window.egui_context().clone();
                window.tabs[position].update_favicon(&context);
            }
            EngineEvent::FullscreenChanged(fullscreen) => {
                if is_active && window.is_fullscreen() != fullscreen {
                    window.set_fullscreen(fullscreen);
                    if fullscreen {
                        let site = site_key(&window.active_tab().url).unwrap_or("This page".into());
                        window
                            .ui
                            .toast(format!("{site} is in full screen. Press Esc to leave"));
                    }
                }
            }
            EngineEvent::Navigation(request) => self.decide_navigation(index, position, request),
            EngineEvent::NewTab(request) => self.open_for_page(index, position, request),
            EngineEvent::Closed => self.close_tab(index, position),
            EngineEvent::Crashed(reason) => {
                log::error!("A page crashed: {reason}");
                tab.crashed = Some(reason);
                tab.loading = false;
                tab.dialogs.clear();
            }
            EngineEvent::Control(control) => self.show_control(index, position, *control),
            EngineEvent::ControlHidden(control) => window.hide_control(id, control),
            EngineEvent::Permission(request) => self.ask_permission(index, position, request),
            EngineEvent::Authentication(request) => {
                tab.dialogs.push_back(Dialog::Authentication {
                    request,
                    username: String::new(),
                    password: String::new(),
                });
            }
            EngineEvent::Console(level, message) => {
                tab.console.push_message(level, message);
                if window.ui.console.is_none() {
                    return;
                }
            }
            EngineEvent::Notification(notification) => {
                let site = site_key(&tab.url).unwrap_or_default();
                let text = format!("{site}: {} {}", notification.title, notification.body);
                window.ui.toast(text);
            }
        }
        if let Some(window) = self.windows.get(index) {
            window.redraw();
        }
    }

    fn url_changed(&mut self, index: usize, position: usize, url: Url) {
        let window = &mut self.windows[index];
        let is_active = position == window.active;
        let tab = &mut window.tabs[position];
        if tab.url != url {
            tab.url = url;
            // The title arrives later. Until then, the old one would be misleading.
            tab.title.clear();
            tab.failure = None;
            let is_loading = tab.loading;
            if is_active {
                window.ui.omnibox.reset();
                window.ui.tooltip = None;
            }
            self.session_changed = true;
            if !is_loading {
                // Pages that are still in memory come back without loading, errors included.
                self.inspect_page(index, position);
            }
        }
        let tab = &mut self.windows[index].tabs[position];
        apply_zoom(tab, &self.profile);
        self.record_visit(index, position);
    }

    /// Add the page to history, unless this visit is there already.
    fn record_visit(&mut self, index: usize, position: usize) {
        let tab = &mut self.windows[index].tabs[position];
        if tab.recorded_url.as_ref() == Some(&tab.url) || !History::is_recordable(&tab.url) {
            tab.recorded_url = tab.recorded_url.take().filter(|url| *url == tab.url);
            return;
        }
        let typed = tab.typed_url.take_if(|typed| *typed == tab.url).is_some();
        if let Err(error) = self.profile.history.record_visit(&tab.url, typed) {
            log::error!("Could not record a visit: {error}");
        }
        tab.recorded_url = Some(tab.url.clone());
        self.history_changed();
    }

    /// Find out what was loaded. Servo shows files it cannot display as garbled text, and does
    /// not say when all it has to show is an error.
    fn inspect_page(&mut self, index: usize, position: usize) {
        let tab = &self.windows[index].tabs[position];
        if !matches!(tab.url.scheme(), "http" | "https") {
            return;
        }
        let (tab_id, url, answers) = (tab.id(), tab.url.clone(), self.answers.clone());
        let script = include_str!("scripts/inspect.js");
        tab.webview.evaluate_javascript(script, move |result| {
            let Ok(JSValue::Array(values)) = result else {
                return;
            };
            if let [
                JSValue::String(content_type),
                JSValue::String(failure),
                JSValue::String(reason),
            ] = values.as_slice()
            {
                answers.borrow_mut().push_back(Answer::Loaded {
                    tab: tab_id,
                    url,
                    content_type: content_type.clone(),
                    failure: failure.clone(),
                    reason: reason.clone(),
                });
            }
        });
    }

    /// Take a page that could not be loaded out of history again.
    fn forget_visit(&mut self, index: usize, position: usize) {
        let tab = &mut self.windows[index].tabs[position];
        if tab.recorded_url.take_if(|url| *url == tab.url).is_some()
            && let Err(error) = self.profile.history.forget_latest_visit(&tab.url)
        {
            log::error!("Could not remove a visit: {error}");
        }
        self.history_changed();
    }

    fn page_loaded(
        &mut self,
        id: WebViewId,
        url: Url,
        content_type: &str,
        failure: &str,
        reason: String,
    ) {
        let Some((index, position)) = self.find_tab(id) else {
            return;
        };
        let window = &mut self.windows[index];
        let tab = &mut window.tabs[position];
        if tab.url != url {
            return;
        }
        match failure {
            "network" => {
                tab.set_failure(Failure::Network(reason));
                self.forget_visit(index, position);
                return;
            }
            "certificate" => {
                tab.set_failure(Failure::Certificate);
                self.forget_visit(index, position);
                return;
            }
            _ => {}
        }
        if !downloads::is_undisplayable(content_type) {
            // A page that failed before may have been loaded again.
            if tab.failure.take().is_some() {
                tab.title = tab.webview.page_title().unwrap_or_default();
                window.redraw();
            }
            self.record_visit(index, position);
            save_title(&self.windows[index].tabs[position], &self.profile);
            return;
        }
        self.start_download(index, url, None, false);
        let window = &mut self.windows[index];
        let tab = &window.tabs[position];
        if tab.webview.can_go_back() {
            tab.webview.go_back(1);
        } else if window.tabs.len() > 1 {
            window.remove_tab(position);
        } else {
            window.tabs[position].load(InternalPage::NewTab.url());
        }
    }

    fn decide_navigation(&mut self, index: usize, position: usize, request: NavigationRequest) {
        let tab = &mut self.windows[index].tabs[position];
        let url = request.url.clone();
        let asked_by_user = tab.requested_url.as_ref() == Some(&url);
        if url.scheme() == internal::SCHEME {
            if url.host_str() == Some("download") {
                request.deny();
                self.download_for_page(index, position, &url);
            } else if asked_by_user || tab.internal_page().is_some() {
                request.allow();
            } else {
                log::warn!("Blocked a page from opening {url}");
                request.deny();
            }
            return;
        }
        if url.scheme() == "file" && !asked_by_user && matches!(tab.url.scheme(), "http" | "https")
        {
            log::warn!("Blocked a website from opening {url}");
            request.deny();
            return;
        }
        if !WEB_SCHEMES.contains(&url.scheme()) {
            request.deny();
            tab.loading = false;
            let already_asking = tab
                .dialogs
                .iter()
                .any(|dialog| matches!(dialog, Dialog::ExternalLink(_)));
            if !already_asking {
                tab.dialogs.push_back(Dialog::ExternalLink(url));
            }
            return;
        }
        if downloads::is_download_url(&url) {
            request.deny();
            tab.loading = false;
            self.start_download(index, url, None, false);
            self.close_if_blank(index, position);
            return;
        }
        request.allow();
    }

    /// A page asked for a download through `rustrome://download/?url=…&name=…`.
    fn download_for_page(&mut self, index: usize, position: usize, request: &Url) {
        let parameter = |name: &str| {
            let mut pairs = request.query_pairs();
            pairs
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.into_owned())
        };
        let page = &self.windows[index].tabs[position].url;
        let Some(url) = parameter("url").and_then(|url| Url::parse(&url).ok()) else {
            return;
        };
        // Any page can navigate to this address, so it may not reach more than the page can.
        let is_allowed = matches!(url.scheme(), "http" | "https" | "data")
            || (url.scheme() == "file" && page.scheme() == "file");
        if is_allowed {
            self.start_download(index, url, parameter("name"), false);
        } else {
            log::warn!("Blocked {page} from downloading a {} address", url.scheme());
        }
    }

    /// Close a tab that was opened by a page for nothing but a download.
    fn close_if_blank(&mut self, index: usize, position: usize) {
        let tab = &self.windows[index].tabs[position];
        if tab.opened_by_page && tab.recorded_url.is_none() && self.windows[index].tabs.len() > 1 {
            self.windows[index].remove_tab(position);
        }
    }

    fn open_for_page(&mut self, index: usize, position: usize, request: CreateNewWebViewRequest) {
        let window = &mut self.windows[index];
        let context: Rc<dyn RenderingContext> = window.rendering_context();
        let webview = window.build_webview(request.builder(context), &self.engine);
        let blank = Url::parse("about:blank").expect("a valid URL");
        let mut tab = Tab::new(webview, blank);
        tab.requested_url = None;
        tab.opened_by_page = true;
        let in_front = position == window.active;
        window.insert_tab(tab, position + 1, in_front);
        self.session_changed = true;
    }

    fn show_control(&mut self, index: usize, position: usize, control: EmbedderControl) {
        let window = &mut self.windows[index];
        let is_active = position == window.active;
        let tab = &mut window.tabs[position];
        let id = control.id();
        let dialog = match control {
            EmbedderControl::SimpleDialog(dialog) => Dialog::Simple(id, dialog),
            EmbedderControl::ContextMenu(menu) => Dialog::ContextMenu(menu),
            EmbedderControl::SelectElement(control) => Dialog::Select {
                control,
                filter: String::new(),
            },
            EmbedderControl::ColorPicker(control) => {
                let color = control.current_color();
                let color = color.map_or([0; 3], |color| [color.red, color.green, color.blue]);
                Dialog::Color { control, color }
            }
            EmbedderControl::FilePicker(picker) => {
                self.pick_upload(index, picker);
                return;
            }
            EmbedderControl::InputMethod(control) => {
                if is_active {
                    window.show_input_method(control);
                }
                return;
            }
            EmbedderControl::Tooltip(tooltip) => {
                if is_active {
                    window.ui.tooltip = Some(Tooltip {
                        id,
                        text: tooltip.text,
                        since: Instant::now(),
                    });
                }
                return;
            }
        };
        // Menus only make sense right away, so they go before questions that are waiting.
        if matches!(
            dialog,
            Dialog::ContextMenu(_) | Dialog::Select { .. } | Dialog::Color { .. }
        ) {
            tab.dialogs.push_front(dialog);
        } else {
            tab.dialogs.push_back(dialog);
        }
    }

    fn ask_permission(&mut self, index: usize, position: usize, request: PermissionRequest) {
        let tab = &mut self.windows[index].tabs[position];
        let Some(site) = site_key(&tab.url) else {
            request.deny();
            return;
        };
        let feature = dialogs::feature_name(request.feature());
        match self.profile.settings.permission(&site, feature) {
            Some(true) => request.allow(),
            Some(false) => request.deny(),
            None => tab.dialogs.push_back(Dialog::Permission { site, request }),
        }
    }

    fn handle_answer(&mut self, answer: Answer) {
        match answer {
            Answer::Loaded {
                tab,
                url,
                content_type,
                failure,
                reason,
            } => {
                self.page_loaded(tab, url, &content_type, &failure, reason);
            }
            Answer::Found {
                tab,
                query,
                current,
                count,
            } => {
                let Some((index, position)) = self.find_tab(tab) else {
                    return;
                };
                let window = &mut self.windows[index];
                if window.active == position
                    && let Some(find) = &mut window.ui.find
                    && find.query == query
                {
                    find.result = Some((current, count));
                    window.redraw();
                }
            }
            Answer::Evaluated(id, kind, text) => {
                let Some((index, position)) = self.find_tab(id) else {
                    return;
                };
                self.windows[index].tabs[position].console.push(kind, text);
                self.windows[index].redraw();
            }
            Answer::Source(id, url, source) => {
                let Some((index, position)) = self.find_tab(id) else {
                    return;
                };
                let address = self.engine.sources.insert(&url, &source);
                let window = &mut self.windows[index];
                let tab = window.create_tab(&self.engine, address);
                window.insert_tab(tab, position + 1, true);
            }
            Answer::Screenshot(id, image) => {
                let Some((index, _)) = self.find_tab(id) else {
                    return;
                };
                let window = self.windows[index].id();
                let (directory, proxy) = (self.download_directory(), self.proxy.clone());
                // Compressing a large picture takes a moment.
                std::thread::spawn(move || {
                    let result = save_screenshot(&image, &directory);
                    let _ = proxy.send_event(UserEvent::ScreenshotSaved(window, result));
                });
            }
            Answer::Failed(id, message) => {
                if let Some((index, _)) = self.find_tab(id) {
                    self.windows[index].ui.toast(message);
                    self.windows[index].redraw();
                }
            }
        }
    }

    fn draw(&mut self, event_loop: &ActiveEventLoop, id: WindowId) {
        let Some(index) = self.window_index(id) else {
            return;
        };
        self.redraws.remove(&id);
        let commands = self.windows[index].draw(
            &mut self.profile,
            &self.downloads,
            !self.closed_tabs.is_empty(),
            &self.engine.user_agent,
        );
        self.run_all(event_loop, id, commands);
        if let Some(index) = self.window_index(id)
            && let Some(find) = &mut self.windows[index].ui.find
            && std::mem::take(&mut find.changed)
        {
            self.find(index, 0);
        }
    }

    /// Exit when the last window is gone, and otherwise decide when to wake up next.
    fn settle(&mut self, event_loop: &ActiveEventLoop) {
        if self.windows.is_empty() && self.startup.is_none() {
            event_loop.exit();
            return;
        }
        let now = Instant::now();
        self.redraws.retain(|id, time| {
            let due = *time <= now;
            if due && let Some(window) = self.windows.iter().find(|window| window.id() == *id) {
                window.redraw();
            }
            !due
        });
        let overdue: Vec<_> = self
            .windows
            .iter_mut()
            .flat_map(|window| {
                let id = window.id();
                window
                    .overdue_shortcuts(now)
                    .into_iter()
                    .map(move |command| (id, command))
            })
            .collect();
        for (id, command) in overdue {
            if let Some(index) = self.window_index(id) {
                self.run(event_loop, index, command);
            }
            if let Some(index) = self.window_index(id) {
                self.windows[index].redraw();
            }
        }
        let deadlines = self
            .windows
            .iter()
            .filter_map(|window| window.shortcut_deadline());
        let mut next = self.redraws.values().copied().chain(deadlines).min();
        if self.session_changed {
            let save_at = self.session_saved + SESSION_SAVE_INTERVAL;
            if save_at <= now {
                self.save_session();
            } else {
                next = Some(next.map_or(save_at, |next| next.min(save_at)));
            }
        }
        event_loop.set_control_flow(next.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn new_events(&mut self, _: &ActiveEventLoop, _: StartCause) {}

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.start(event_loop);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Wake => {
                // Cleared first, so that a wake during the work is not lost.
                self.waker.pending.store(false, Ordering::Release);
                self.spin(event_loop);
            }
            UserEvent::Redraw(window, delay) => {
                // A delay of "never" overflows, and then there is nothing to schedule.
                if let Some(time) = Instant::now().checked_add(delay) {
                    let entry = self.redraws.entry(window).or_insert(time);
                    *entry = time.min(*entry);
                }
            }
            UserEvent::DownloadsChanged => self.downloads_changed(),
            UserEvent::Message(message) => self.receive_message(event_loop, &message),
            UserEvent::FilesPicked(id, files) => self.files_picked(id, files),
            UserEvent::ScreenshotSaved(window, result) => {
                if let Some(index) = self.window_index(window) {
                    self.windows[index].ui.toast(match result {
                        Ok(path) => format!("Saved {}", path.display()),
                        Err(error) => format!("Could not save the screenshot: {error}"),
                    });
                    self.windows[index].redraw();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(index) = self.window_index(id) else {
            return;
        };
        match &event {
            WindowEvent::RedrawRequested => self.draw(event_loop, id),
            WindowEvent::ThemeChanged(_) => self.windows[index].update_theme(&self.profile),
            _ => {
                if let WindowEvent::Focused(true) = event {
                    self.last_window = Some(id);
                }
                let commands = self.windows[index].handle_event(&event);
                self.run_all(event_loop, id, commands);
            }
        }
        self.spin(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.settle(event_loop);
    }
}

fn session_tab(url: Url) -> SessionTab {
    SessionTab {
        url,
        title: String::new(),
        pinned: false,
    }
}

fn reload(tab: &mut Tab) {
    if tab.crashed.is_some() {
        // The page that would have to reload itself is gone.
        tab.load(tab.url.clone());
    } else {
        tab.requested_url = Some(tab.url.clone());
        tab.webview.reload();
    }
}

fn apply_zoom(tab: &Tab, profile: &Profile) {
    let level = profile.settings.zoom_for(&tab.url);
    if (tab.webview.page_zoom() - level).abs() > 0.001 {
        tab.webview.set_page_zoom(level);
    }
}

/// Give the page a name in history, once its visit is there.
fn save_title(tab: &Tab, profile: &Profile) {
    // The titles of Servo's error pages must not replace the real one.
    if matches!(
        tab.title.as_str(),
        "" | "Error loading page" | "Certificate error"
    ) {
        return;
    }
    if tab.recorded_url.as_ref() == Some(&tab.url)
        && let Err(error) = profile.history.set_title(&tab.url, &tab.title)
    {
        log::error!("Could not save a title: {error}");
    }
}

fn find_script(query: &str, step: i32) -> String {
    let query = serde_json::Value::from(query);
    format!(
        "{}({query}, {step})",
        include_str!("scripts/find.js").trim_end()
    )
}

fn describe_script_error(error: &servo::JavaScriptEvaluationError) -> String {
    use servo::JavaScriptEvaluationError as Error;
    match error {
        Error::EvaluationFailure(_) => "The script threw an error".into(),
        Error::CompilationFailure => "The script has a syntax error".into(),
        Error::DocumentNotFound | Error::WebViewNotReady => "The page is still loading".into(),
        other => format!("{other:?}"),
    }
}

fn save_screenshot(image: &RgbaImage, directory: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    let time = chrono::Local::now().format("%Y-%m-%d %H.%M.%S");
    let path = (1..100)
        .map(|attempt| match attempt {
            1 => directory.join(format!("Screenshot {time}.png")),
            _ => directory.join(format!("Screenshot {time} ({attempt}).png")),
        })
        .find(|path| !path.exists())
        .ok_or("there are too many screenshots already")?;
    headless::save_png(image, &path)?;
    Ok(path)
}

/// What a second launch tells the browser that is already running.
pub fn message(addresses: &[Url], new_window: bool) -> String {
    let addresses: Vec<_> = addresses.iter().map(Url::as_str).collect();
    json!({ "addresses": addresses, "new_window": new_window }).to_string()
}

fn parse_message(message: &str) -> Option<(Vec<Url>, bool)> {
    let value: serde_json::Value = serde_json::from_str(message).ok()?;
    let addresses = value["addresses"].as_array()?;
    let addresses = addresses
        .iter()
        .filter_map(|address| Url::parse(address.as_str()?).ok())
        .collect();
    Some((addresses, value["new_window"].as_bool()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_round_trip() {
        let urls = vec![Url::parse("https://example.com/a?b=\"c\"").unwrap()];
        assert_eq!(parse_message(&message(&urls, true)), Some((urls, true)));
        assert_eq!(
            parse_message(&message(&[], false)),
            Some((Vec::new(), false))
        );
        assert_eq!(parse_message("{}"), None);
        assert_eq!(parse_message("hello"), None);
    }

    #[test]
    fn find_queries_cannot_break_out_of_the_script() {
        let script = find_script("\"); alert(1); (\"", 1);
        assert!(script.ends_with(r#"("\"); alert(1); (\"", 1)"#), "{script}");
    }
}
