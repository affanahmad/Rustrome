//! How a page's address is presented: its security state and display form.

use url::{Host, Url};

use crate::internal;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Security {
    /// Loaded over an authenticated, encrypted connection.
    Secure,
    /// Loaded over plain HTTP from another machine.
    NotSecure,
    /// From this computer: a file, or a loopback server.
    Local,
    /// One of the browser's own pages.
    Internal,
    /// Something without a meaningful origin, such as `data:` or `about:`.
    Neutral,
}

impl Security {
    pub fn of(url: &Url) -> Self {
        match url.scheme() {
            "https" | "wss" => Security::Secure,
            "http" | "ws" if is_loopback(url) => Security::Local,
            "http" | "ws" => Security::NotSecure,
            "file" => Security::Local,
            internal::SCHEME => Security::Internal,
            _ => Security::Neutral,
        }
    }
}

pub fn is_loopback(url: &Url) -> bool {
    match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost" || domain.ends_with(".localhost"),
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

/// The key used to remember per-site choices such as zoom and permissions.
///
/// This is the full origin, so that `http://example.com` never inherits a permission
/// that was granted to `https://example.com`.
pub fn site_key(url: &Url) -> Option<String> {
    let origin = url.origin();
    origin.is_tuple().then(|| origin.ascii_serialization())
}

/// A URL as the omnibox shows it while it is not being edited.
///
/// Like Chrome, this hides `https://`, a leading `www.` and a bare trailing slash. It
/// keeps `http://` hidden too because the omnibox shows a "Not secure" label instead.
/// Credentials are always hidden: they are a common way to disguise the real host.
pub fn display_url(url: &Url) -> String {
    if !matches!(url.scheme(), "http" | "https") {
        return url.to_string();
    }
    let Some(host) = url.host_str() else {
        return url.to_string();
    };
    let mut display = host.strip_prefix("www.").unwrap_or(host).to_owned();
    if let Some(port) = url.port() {
        display.push_str(&format!(":{port}"));
    }
    if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
        display.push_str(url.path());
    }
    if let Some(query) = url.query() {
        display.push('?');
        display.push_str(query);
    }
    if let Some(fragment) = url.fragment() {
        display.push('#');
        display.push_str(fragment);
    }
    display
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn classifies_security() {
        assert_eq!(Security::of(&url("https://a.com")), Security::Secure);
        assert_eq!(Security::of(&url("http://a.com")), Security::NotSecure);
        assert_eq!(Security::of(&url("http://localhost:3000")), Security::Local);
        assert_eq!(Security::of(&url("http://127.0.0.1")), Security::Local);
        assert_eq!(Security::of(&url("http://[::1]/")), Security::Local);
        assert_eq!(
            Security::of(&url("http://localhost.evil.com")),
            Security::NotSecure
        );
        assert_eq!(Security::of(&url("file:///tmp/a.html")), Security::Local);
        assert_eq!(Security::of(&url("rustrome://newtab")), Security::Internal);
        assert_eq!(Security::of(&url("data:text/html,x")), Security::Neutral);
    }

    #[test]
    fn shortens_urls_for_display() {
        assert_eq!(
            display_url(&url("https://www.rust-lang.org/")),
            "rust-lang.org"
        );
        assert_eq!(display_url(&url("https://a.com/b?c#d")), "a.com/b?c#d");
        assert_eq!(display_url(&url("https://a.com/?q=1")), "a.com/?q=1");
        assert_eq!(display_url(&url("http://localhost:80/x")), "localhost/x");
        assert_eq!(display_url(&url("http://localhost:81/x")), "localhost:81/x");
        assert_eq!(
            display_url(&url("https://google.com@evil.com/")),
            "evil.com"
        );
        assert_eq!(display_url(&url("about:blank")), "about:blank");
    }

    #[test]
    fn site_keys_separate_schemes() {
        assert_eq!(site_key(&url("https://a.com/x")).unwrap(), "https://a.com");
        assert_ne!(
            site_key(&url("http://a.com")),
            site_key(&url("https://a.com"))
        );
        assert_eq!(site_key(&url("data:text/html,x")), None);
    }
}
