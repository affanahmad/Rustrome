//! Turning what the user types in the address bar into somewhere to go.

use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::PathBuf;

use url::Url;

use crate::bookmarks::Bookmarks;
use crate::history::History;
use crate::internal;
use crate::search::SearchEngine;
use crate::site;

/// Endings that look like a domain (`main.js`) but are far more likely to be a file name
/// someone wants to search for. None of these is a real top-level domain.
const FILE_ENDINGS: &[&str] = &[
    "bat", "cfg", "conf", "cpp", "css", "csv", "dll", "doc", "docx", "exe", "gif", "htm", "html",
    "ini", "java", "jpeg", "jpg", "js", "json", "jsx", "lock", "log", "mp3", "pdf", "php", "png",
    "ppt", "pptx", "rb", "sql", "svg", "toml", "ts", "tsx", "txt", "wasm", "xls", "xlsx", "xml",
    "yaml", "yml",
];

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Destination {
    Url(Url),
    Search { query: String, url: Url },
}

impl Destination {
    pub fn url(&self) -> &Url {
        match self {
            Destination::Url(url) | Destination::Search { url, .. } => url,
        }
    }
}

/// Decide where typed text leads. Returns `None` for blank input.
pub fn resolve(input: &str, engine: SearchEngine) -> Option<Destination> {
    let input = input.trim();
    if input.is_empty() {
        return None;
    }
    let search = |query: &str| {
        let query = query.trim();
        (!query.is_empty()).then(|| Destination::Search {
            query: query.to_owned(),
            url: engine.search_url(query),
        })
    };
    // As in Chrome, a leading question mark always means "search".
    if let Some(query) = input.strip_prefix('?') {
        return search(query);
    }
    if let Some(url) = as_url(input) {
        return Some(Destination::Url(url));
    }
    search(input)
}

fn as_url(input: &str) -> Option<Url> {
    if let Some(path) = as_file_path(input) {
        return Url::from_file_path(path).ok();
    }
    if let Some(url) = with_explicit_scheme(input) {
        return Some(url);
    }

    let end_of_host = input.find(['/', '?', '#']).unwrap_or(input.len());
    let (authority, rest) = input.split_at(end_of_host);
    if authority.is_empty() || authority.contains(char::is_whitespace) {
        return None;
    }
    let host_and_port = authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host);
    // "someone@example.com" on its own is an email address, not a login for a website.
    if host_and_port.len() != authority.len() && rest.is_empty() && !authority.contains(':') {
        return None;
    }
    let (host, port) = split_port(host_and_port)?;

    let is_ip = host.parse::<Ipv4Addr>().is_ok()
        || host
            .strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .is_some_and(|host| host.parse::<Ipv6Addr>().is_ok());
    let is_local_name = host.eq_ignore_ascii_case("localhost")
        || host.to_ascii_lowercase().ends_with(".localhost")
        || host.to_ascii_lowercase().ends_with(".local");
    // A single word is a host only if the user made that clear, with a port or a slash.
    let is_intranet_name =
        !host.contains('.') && is_valid_domain(host) && (port.is_some() || rest == "/");

    if !(is_ip || is_local_name || is_intranet_name || looks_like_domain(host)) {
        return None;
    }
    let scheme = if is_ip || is_local_name || is_intranet_name {
        "http"
    } else {
        "https"
    };
    Url::parse(&format!("{scheme}://{input}")).ok()
}

fn with_explicit_scheme(input: &str) -> Option<Url> {
    let (scheme, rest) = input.split_once(':')?;
    match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" | "file" | internal::SCHEME if rest.starts_with('/') => Url::parse(input)
            .ok()
            .filter(|url| url.scheme() == "file" || url.has_host()),
        // Muscle memory from Chrome: chrome://settings opens our settings.
        "chrome" if rest.starts_with("//") => {
            Url::parse(&format!("{}:{rest}", internal::SCHEME)).ok()
        }
        // `javascript:` is deliberately missing. Pasting such a URL is a common trick to
        // make people run an attacker's script on the page they are looking at.
        "about" | "data" | "blob" => Url::parse(input).ok(),
        _ => None,
    }
}

fn as_file_path(input: &str) -> Option<PathBuf> {
    if let Some(rest) = input.strip_prefix("~/") {
        return std::env::home_dir().map(|home| home.join(rest));
    }
    let path = PathBuf::from(input);
    // "//example.com" is a scheme-relative URL rather than a path.
    (path.is_absolute() && !input.starts_with("//")).then_some(path)
}

/// Split `host:port`, rejecting anything after the colon that is not a port number.
fn split_port(host_and_port: &str) -> Option<(&str, Option<u16>)> {
    if host_and_port.starts_with('[') {
        let end = host_and_port.find(']')? + 1;
        let (host, rest) = host_and_port.split_at(end);
        return match rest.strip_prefix(':') {
            Some(port) => Some((host, Some(port.parse().ok()?))),
            None if rest.is_empty() => Some((host, None)),
            None => None,
        };
    }
    match host_and_port.split_once(':') {
        Some((host, port)) => Some((host, Some(port.parse().ok()?))),
        None => Some((host_and_port, None)),
    }
}

fn is_valid_domain(host: &str) -> bool {
    !host.is_empty()
        && host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .chars()
                    .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        })
}

fn looks_like_domain(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    let Some((_, ending)) = host.rsplit_once('.') else {
        return false;
    };
    let ending = ending.to_lowercase();
    is_valid_domain(host)
        && ending.chars().count() >= 2
        && (ending.chars().all(char::is_alphabetic) || ending.starts_with("xn--"))
        && !FILE_ENDINGS.contains(&ending.as_str())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SuggestionKind {
    Navigate,
    Search,
    Bookmark,
    History,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Suggestion {
    pub kind: SuggestionKind,
    /// The main line: a page title, or the text that will be searched for.
    pub title: String,
    /// The secondary line: an address, or the name of the search engine.
    pub detail: String,
    pub url: Url,
}

/// What to list under the omnibox. The first entry is always what pressing Enter does.
pub fn suggest(
    input: &str,
    engine: SearchEngine,
    bookmarks: &Bookmarks,
    history: &History,
    limit: usize,
) -> Vec<Suggestion> {
    let Some(destination) = resolve(input, engine) else {
        return Vec::new();
    };
    let mut suggestions = Vec::new();
    let search_entry = |query: &str| Suggestion {
        kind: SuggestionKind::Search,
        title: query.to_owned(),
        detail: format!("{} search", engine.name()),
        url: engine.search_url(query),
    };
    let typed_url = match &destination {
        Destination::Url(url) => {
            suggestions.push(Suggestion {
                kind: SuggestionKind::Navigate,
                title: site::display_url(url),
                detail: String::new(),
                url: url.clone(),
            });
            true
        }
        Destination::Search { query, .. } => {
            suggestions.push(search_entry(query));
            false
        }
    };

    let mut add = |suggestion: Suggestion| {
        if suggestions.len() < limit && !suggestions.iter().any(|other| other.url == suggestion.url)
        {
            suggestions.push(suggestion);
        }
    };
    let query = input.trim();
    for bookmark in bookmarks.search(query).take(3) {
        add(Suggestion {
            kind: SuggestionKind::Bookmark,
            title: bookmark.title.clone(),
            detail: site::display_url(&bookmark.url),
            url: bookmark.url.clone(),
        });
    }
    // Leave a place for the search entry that is added below.
    let history_limit = limit.saturating_sub(usize::from(typed_url));
    for entry in history.suggest(query, history_limit) {
        let detail = site::display_url(&entry.url);
        add(Suggestion {
            kind: SuggestionKind::History,
            title: if entry.title.is_empty() {
                detail.clone()
            } else {
                entry.title
            },
            detail,
            url: entry.url,
        });
    }
    if typed_url && limit > 1 {
        // Offer a way to search for text that happens to look like an address.
        suggestions.truncate(limit - 1);
        suggestions.push(search_entry(query));
    }
    suggestions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(input: &str) -> String {
        match resolve(input, SearchEngine::Google) {
            Some(Destination::Url(url)) => url.to_string(),
            Some(Destination::Search { query, .. }) => format!("search:{query}"),
            None => "nothing".into(),
        }
    }

    #[test]
    fn recognises_addresses() {
        assert_eq!(go("example.com"), "https://example.com/");
        assert_eq!(go("  example.com/a b "), "https://example.com/a%20b");
        assert_eq!(go("http://example.com"), "http://example.com/");
        assert_eq!(go("HTTPS://Example.com"), "https://example.com/");
        assert_eq!(go("example.com:8443/x"), "https://example.com:8443/x");
        assert_eq!(
            go("sub.example.co.uk?q=1"),
            "https://sub.example.co.uk/?q=1"
        );
        assert_eq!(go("münchen.de"), "https://xn--mnchen-3ya.de/");
        assert_eq!(go("about:blank"), "about:blank");
        assert_eq!(go("data:text/html,hi"), "data:text/html,hi");
        assert_eq!(go("user:pw@example.com"), "https://user:pw@example.com/");
    }

    #[test]
    fn local_servers_use_http() {
        assert_eq!(go("localhost"), "http://localhost/");
        assert_eq!(go("localhost:3000/app"), "http://localhost:3000/app");
        assert_eq!(go("127.0.0.1:8080"), "http://127.0.0.1:8080/");
        assert_eq!(go("[::1]:8080"), "http://[::1]:8080/");
        assert_eq!(go("printer.local"), "http://printer.local/");
        assert_eq!(go("router/"), "http://router/");
        assert_eq!(go("devbox:9000"), "http://devbox:9000/");
    }

    #[test]
    fn everything_else_is_a_search() {
        assert_eq!(go("rust"), "search:rust");
        assert_eq!(
            go("how do lifetimes work?"),
            "search:how do lifetimes work?"
        );
        assert_eq!(go("what is example.com"), "search:what is example.com");
        assert_eq!(go("?example.com"), "search:example.com");
        assert_eq!(go("node.js"), "search:node.js");
        assert_eq!(go("Cargo.toml"), "search:Cargo.toml");
        assert_eq!(go("3.14"), "search:3.14");
        assert_eq!(go("e.g."), "search:e.g.");
        assert_eq!(go("std::vec::Vec"), "search:std::vec::Vec");
        assert_eq!(go("error: expected item"), "search:error: expected item");
        assert_eq!(go("someone@example.com"), "search:someone@example.com");
        assert_eq!(go("a..b"), "search:a..b");
        assert_eq!(go(""), "nothing");
        assert_eq!(go(" ? "), "nothing");
    }

    #[test]
    fn pasted_scripts_never_run() {
        assert_eq!(go("javascript:alert(1)"), "search:javascript:alert(1)");
        assert_eq!(go("JavaScript:alert(1)"), "search:JavaScript:alert(1)");
    }

    #[test]
    fn internal_pages_and_chrome_aliases() {
        assert_eq!(go("rustrome://settings"), "rustrome://settings");
        assert_eq!(go("chrome://settings"), "rustrome://settings");
    }

    #[cfg(unix)]
    #[test]
    fn absolute_paths_open_files() {
        assert_eq!(go("/tmp/a page.html"), "file:///tmp/a%20page.html");
        assert!(go("~/notes.html").starts_with("file:///"));
    }

    #[test]
    fn suggestions_start_with_the_enter_action() {
        let mut bookmarks = Bookmarks::default();
        bookmarks.add(
            "Rust Language",
            Url::parse("https://www.rust-lang.org/").unwrap(),
        );
        let history = History::in_memory().unwrap();
        let docs = Url::parse("https://doc.rust-lang.org/std/").unwrap();
        history.record_visit(&docs, false).unwrap();
        history.set_title(&docs, "std - Rust").unwrap();

        let list = suggest("rust", SearchEngine::Google, &bookmarks, &history, 6);
        let kinds: Vec<_> = list.iter().map(|s| s.kind).collect();
        assert_eq!(
            kinds,
            [
                SuggestionKind::Search,
                SuggestionKind::Bookmark,
                SuggestionKind::History
            ]
        );

        let list = suggest(
            "rust-lang.org",
            SearchEngine::Google,
            &bookmarks,
            &history,
            6,
        );
        assert_eq!(list[0].kind, SuggestionKind::Navigate);
        assert_eq!(list.last().unwrap().kind, SuggestionKind::Search);
        assert!(suggest("  ", SearchEngine::Google, &bookmarks, &history, 6).is_empty());
        assert_eq!(
            suggest(
                "rust-lang.org",
                SearchEngine::Google,
                &bookmarks,
                &history,
                2
            )
            .len(),
            2
        );
    }
}
