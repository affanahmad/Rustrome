//! One browser tab.

use std::collections::VecDeque;

use egui::TextureHandle;
use rustrome_core::internal::InternalPage;
use rustrome_core::session::SessionTab;
use servo::{ConsoleLogLevel, JSValue, LoadStatus, PixelFormat, WebView, WebViewId};
use url::Url;

use crate::dialogs::Dialog;

const MAX_CONSOLE_ENTRIES: usize = 1000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConsoleKind {
    Message,
    Warning,
    Error,
    Input,
    Result,
}

pub struct ConsoleEntry {
    pub kind: ConsoleKind,
    pub text: String,
}

#[derive(Default)]
pub struct Console {
    pub entries: VecDeque<ConsoleEntry>,
}

impl Console {
    pub fn push(&mut self, kind: ConsoleKind, text: String) {
        if self.entries.len() == MAX_CONSOLE_ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(ConsoleEntry { kind, text });
    }

    pub fn push_message(&mut self, level: ConsoleLogLevel, text: String) {
        let kind = match level {
            ConsoleLogLevel::Error => ConsoleKind::Error,
            ConsoleLogLevel::Warn => ConsoleKind::Warning,
            _ => ConsoleKind::Message,
        };
        self.push(kind, text);
    }
}

/// Why a page could not be loaded.
pub enum Failure {
    Network(String),
    /// The site's certificate was rejected.
    Certificate,
}

pub struct Tab {
    pub webview: WebView,
    pub url: Url,
    pub title: String,
    pub favicon: Option<TextureHandle>,
    pub pinned: bool,
    pub loading: bool,
    pub crashed: Option<String>,
    pub failure: Option<Failure>,
    pub console: Console,
    /// Questions from the page. The first one is on screen, and the rest wait their turn.
    pub dialogs: VecDeque<Dialog>,
    /// The address last entered by the user, which decides how the visit is counted.
    pub typed_url: Option<Url>,
    /// The address the browser itself asked for, as opposed to the page.
    pub requested_url: Option<Url>,
    /// The last address added to history, so that one visit is not recorded twice.
    pub recorded_url: Option<Url>,
    /// Whether a page opened this tab. It is closed again if it only leads to a download.
    pub opened_by_page: bool,
}

impl Tab {
    pub fn new(webview: WebView, url: Url) -> Self {
        Self {
            webview,
            title: String::new(),
            favicon: None,
            pinned: false,
            loading: false,
            crashed: None,
            failure: None,
            console: Console::default(),
            dialogs: VecDeque::new(),
            typed_url: None,
            requested_url: Some(url.clone()),
            recorded_url: None,
            opened_by_page: false,
            url,
        }
    }

    pub fn id(&self) -> WebViewId {
        self.webview.id()
    }

    /// The browser page shown in this tab, if it is not showing web content.
    pub fn internal_page(&self) -> Option<InternalPage> {
        InternalPage::from_url(&self.url)
    }

    pub fn display_title(&self) -> String {
        if let Some(page) = self.internal_page() {
            return page.title().into();
        }
        if self.crashed.is_some() {
            return "Aw, snap!".into();
        }
        if self.failure.is_some() {
            return rustrome_core::site::display_url(&self.url);
        }
        if !self.title.trim().is_empty() {
            return self.title.trim().into();
        }
        rustrome_core::site::display_url(&self.url)
    }

    pub fn load(&mut self, url: Url) {
        self.crashed = None;
        self.failure = None;
        self.dialogs.clear();
        self.requested_url = Some(url.clone());
        self.loading = true;
        self.webview.load(url);
    }

    /// Servo has a page of its own for errors, which ours covers.
    pub fn set_failure(&mut self, failure: Failure) {
        self.failure = Some(failure);
        self.favicon = None;
        self.title.clear();
    }

    pub fn is_blank(&self) -> bool {
        self.url.as_str() == "about:blank"
    }

    pub fn update_load_status(&mut self, status: LoadStatus) {
        self.loading = matches!(status, LoadStatus::Started | LoadStatus::HeadParsed);
        if status == LoadStatus::Started {
            self.crashed = None;
            self.failure = None;
            self.favicon = None;
        }
    }

    pub fn update_favicon(&mut self, context: &egui::Context) {
        let Some(icon) = self.webview.favicon().filter(|_| self.failure.is_none()) else {
            self.favicon = None;
            return;
        };
        let size = [icon.width as usize, icon.height as usize];
        let data = icon.data();
        let image = match icon.format {
            PixelFormat::RGBA8 if data.len() == size[0] * size[1] * 4 => {
                egui::ColorImage::from_rgba_premultiplied(size, data)
            }
            PixelFormat::BGRA8 if data.len() == size[0] * size[1] * 4 => {
                let mut rgba = data.to_vec();
                for pixel in rgba.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2);
                }
                egui::ColorImage::from_rgba_premultiplied(size, &rgba)
            }
            PixelFormat::RGB8 if data.len() == size[0] * size[1] * 3 => {
                egui::ColorImage::from_rgb(size, data)
            }
            PixelFormat::K8 if data.len() == size[0] * size[1] => {
                egui::ColorImage::from_gray(size, data)
            }
            _ => return,
        };
        let options =
            egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        self.favicon = Some(context.load_texture("favicon", image, options));
    }

    pub fn to_session(&self) -> SessionTab {
        SessionTab {
            url: self.url.clone(),
            title: self.display_title(),
            pinned: self.pinned,
        }
    }
}

/// Show a script's result the way a console does.
pub fn describe_value(value: &JSValue) -> String {
    match value {
        JSValue::String(text) => format!("{text:?}"),
        other => describe_nested(other, 0),
    }
}

fn describe_nested(value: &JSValue, depth: usize) -> String {
    if depth > 6 {
        return "…".into();
    }
    match value {
        JSValue::Undefined => "undefined".into(),
        JSValue::Null => "null".into(),
        JSValue::Boolean(value) => value.to_string(),
        JSValue::Number(value) => value.to_string(),
        JSValue::String(text) => format!("{text:?}"),
        JSValue::Element(_) => "<element>".into(),
        JSValue::ShadowRoot(_) => "<shadow root>".into(),
        JSValue::Frame(_) => "<frame>".into(),
        JSValue::Window(_) => "<window>".into(),
        JSValue::Array(items) => {
            let items: Vec<_> = items
                .iter()
                .map(|item| describe_nested(item, depth + 1))
                .collect();
            format!("[{}]", items.join(", "))
        }
        JSValue::Object(entries) => {
            let mut entries: Vec<_> = entries
                .iter()
                .map(|(key, value)| format!("{key}: {}", describe_nested(value, depth + 1)))
                .collect();
            entries.sort();
            if entries.is_empty() {
                "{}".into()
            } else {
                format!("{{ {} }}", entries.join(", "))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn values_read_like_javascript() {
        assert_eq!(describe_value(&JSValue::Number(3.0)), "3");
        assert_eq!(describe_value(&JSValue::String("a\"b".into())), r#""a\"b""#);
        let object = JSValue::Object(HashMap::from([
            (
                "b".to_owned(),
                JSValue::Array(vec![JSValue::Null, JSValue::Boolean(true)]),
            ),
            ("a".to_owned(), JSValue::Undefined),
        ]));
        assert_eq!(describe_value(&object), "{ a: undefined, b: [null, true] }");
    }

    #[test]
    fn the_console_forgets_old_entries() {
        let mut console = Console::default();
        for index in 0..MAX_CONSOLE_ENTRIES + 5 {
            console.push(ConsoleKind::Message, index.to_string());
        }
        assert_eq!(console.entries.len(), MAX_CONSOLE_ENTRIES);
        assert_eq!(console.entries[0].text, "5");
    }
}
