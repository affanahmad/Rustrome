//! Serves documents for `rustrome://` addresses.
//!
//! The browser's own pages are drawn with native widgets, on top of the page area, where
//! web content has no access to them. What is served here is just a placeholder document
//! with the right title. It gives each page a normal entry in the tab's session history.

use std::collections::HashMap;
use std::future::{Future, ready};
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use rustrome_core::internal::{InternalPage, SCHEME};
use servo::protocol_handler::{
    DoneChannel, FetchContext, NetworkError, ProtocolHandler, Request, ResourceFetchTiming,
    Response, ResponseBody,
};
use url::Url;

const SOURCE_HOST: &str = "source";
const MAX_SOURCES: usize = 20;

/// Page sources waiting to be shown by a "view source" tab.
#[derive(Clone, Default)]
pub struct SourceStore(Arc<Mutex<Sources>>);

#[derive(Default)]
struct Sources {
    pages: HashMap<u64, String>,
    last_id: u64,
}

impl SourceStore {
    /// Keep a document, and return the address that shows it.
    pub fn insert(&self, page: &Url, source: &str) -> Url {
        let mut sources = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sources.last_id += 1;
        let id = sources.last_id;
        sources.pages.insert(id, render_source(page, source));
        sources
            .pages
            .retain(|other, _| other + MAX_SOURCES as u64 > id);
        Url::parse(&format!("{SCHEME}://{SOURCE_HOST}/{id}")).expect("source URLs are valid")
    }

    fn get(&self, id: &str) -> Option<String> {
        let sources = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        sources.pages.get(&id.parse().ok()?).cloned()
    }
}

pub struct InternalProtocol {
    sources: SourceStore,
}

impl InternalProtocol {
    pub fn new(sources: SourceStore) -> Self {
        Self { sources }
    }

    fn document(&self, url: &Url) -> Option<String> {
        if url.host_str() == Some(SOURCE_HOST) {
            return self.sources.get(url.path().trim_start_matches('/'));
        }
        let page = InternalPage::from_url(url)?;
        Some(format!(
            "<!DOCTYPE html><meta charset=utf-8><title>{}</title>",
            escape(page.title())
        ))
    }
}

impl ProtocolHandler for InternalProtocol {
    fn load(
        &self,
        request: &mut Request,
        _: &mut DoneChannel,
        _: &FetchContext,
    ) -> Pin<Box<dyn Future<Output = Response> + Send>> {
        let url = request.current_url();
        let Some(document) = self.document(url.as_url()) else {
            return Box::pin(ready(Response::network_error(
                NetworkError::ResourceLoadError("There is no such page".into()),
            )));
        };
        let mut response = Response::new(url, ResourceFetchTiming::new(request.timing_type()));
        response.headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("text/html; charset=utf-8"),
        );
        *response.body.lock() = ResponseBody::Done(document.into_bytes());
        Box::pin(ready(response))
    }

    fn is_secure(&self) -> bool {
        true
    }
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Turn a page's source into a document with numbered lines and coloured tags.
fn render_source(page: &Url, source: &str) -> String {
    let mut lines = String::with_capacity(source.len() * 2);
    let mut state = Markup::Text;
    for (index, line) in source.lines().enumerate() {
        lines.push_str(&format!("<div><i>{}</i>", index + 1));
        state = highlight_line(line, state, &mut lines);
        lines.push_str("</div>");
    }
    format!(
        "<!DOCTYPE html><meta charset=utf-8><title>view-source:{title}</title><style>
        :root {{ color-scheme: light }}
        body {{ margin: 0; background: #fff; color: #202124; font: 13px/1.5 monospace }}
        main {{ padding: 8px 16px 8px 64px }}
        div {{ position: relative; min-height: 1.5em; white-space: pre-wrap; overflow-wrap: anywhere }}
        i {{ position: absolute; left: -64px; width: 48px; text-align: right; font-style: normal;
             color: #80868b; user-select: none }}
        .t {{ color: #881280 }} .c {{ color: #236e25 }}
        </style><main>{lines}</main>",
        title = escape(page.as_str()),
    )
}

#[derive(Clone, Copy, PartialEq)]
enum Markup {
    Text,
    Tag,
    Comment,
}

impl Markup {
    fn class(self) -> Option<&'static str> {
        match self {
            Markup::Text => None,
            Markup::Tag => Some("t"),
            Markup::Comment => Some("c"),
        }
    }
}

/// Append one highlighted line. Tags and comments can continue on the next line, so the
/// state at the end of the line is returned.
fn highlight_line(mut line: &str, mut state: Markup, output: &mut String) -> Markup {
    while !line.is_empty() {
        let (end, next) = match state {
            Markup::Text => match line.find('<') {
                Some(0) if line.starts_with("<!--") => (0, Markup::Comment),
                Some(0)
                    if line[1..]
                        .starts_with(|c: char| c.is_ascii_alphabetic() || "/!?".contains(c)) =>
                {
                    (0, Markup::Tag)
                }
                Some(0) => (1, Markup::Text),
                Some(index) => (index, Markup::Text),
                None => (line.len(), Markup::Text),
            },
            Markup::Tag => match line.find('>') {
                Some(index) => (index + 1, Markup::Text),
                None => (line.len(), Markup::Tag),
            },
            Markup::Comment => match line.find("-->") {
                Some(index) => (index + 3, Markup::Text),
                None => (line.len(), Markup::Comment),
            },
        };
        let (text, rest) = line.split_at(end);
        if !text.is_empty() {
            match state.class() {
                Some(class) => {
                    output.push_str(&format!("<span class={class}>{}</span>", escape(text)));
                }
                None => output.push_str(&escape(text)),
            }
        }
        line = rest;
        state = next;
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_escaped_and_expire() {
        let store = SourceStore::default();
        let page = Url::parse("https://a.com/?<script>").unwrap();
        let first = store.insert(&page, "<p>a</p>\n<!-- <b> -->\n1 < 2");
        let html = store.get("1").unwrap();
        assert!(html.contains(
            "<div><i>1</i><span class=t>&lt;p&gt;</span>a<span class=t>&lt;/p&gt;</span></div>"
        ));
        assert!(html.contains("<div><i>2</i><span class=c>&lt;!-- &lt;b&gt; --&gt;</span></div>"));
        assert!(html.contains("<div><i>3</i>1 &lt; 2</div>"));
        assert!(!html.contains("<script>"));
        assert_eq!(first.as_str(), "rustrome://source/1");
        for _ in 0..MAX_SOURCES {
            store.insert(&page, "");
        }
        assert!(store.get("1").is_none());
        assert!(store.get("2").is_some());
    }

    #[test]
    fn comments_span_lines() {
        let mut output = String::new();
        let state = highlight_line("a <!-- b", Markup::Text, &mut output);
        assert!(state == Markup::Comment);
        assert!(highlight_line("c --> d", state, &mut output) == Markup::Text);
        assert_eq!(
            output,
            "a <span class=c>&lt;!-- b</span><span class=c>c --&gt;</span> d"
        );
    }

    #[test]
    fn internal_pages_have_titles() {
        let protocol = InternalProtocol::new(SourceStore::default());
        let page = protocol.document(&InternalPage::Settings.url()).unwrap();
        assert!(page.contains("<title>Settings</title>"));
        assert!(
            protocol
                .document(&Url::parse("rustrome://nope/").unwrap())
                .is_none()
        );
    }
}
