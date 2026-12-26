//! The browser's own `rustrome://` pages.

use url::Url;

pub const SCHEME: &str = "rustrome";

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum InternalPage {
    NewTab,
    History,
    Bookmarks,
    Downloads,
    Settings,
    Version,
}

impl InternalPage {
    pub const ALL: [InternalPage; 6] = [
        InternalPage::NewTab,
        InternalPage::History,
        InternalPage::Bookmarks,
        InternalPage::Downloads,
        InternalPage::Settings,
        InternalPage::Version,
    ];

    pub fn host(self) -> &'static str {
        match self {
            InternalPage::NewTab => "newtab",
            InternalPage::History => "history",
            InternalPage::Bookmarks => "bookmarks",
            InternalPage::Downloads => "downloads",
            InternalPage::Settings => "settings",
            InternalPage::Version => "version",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            InternalPage::NewTab => "New Tab",
            InternalPage::History => "History",
            InternalPage::Bookmarks => "Bookmarks",
            InternalPage::Downloads => "Downloads",
            InternalPage::Settings => "Settings",
            InternalPage::Version => "About Rustrome",
        }
    }

    pub fn url(self) -> Url {
        Url::parse(&format!("{SCHEME}://{}/", self.host())).expect("internal URLs are valid")
    }

    pub fn from_url(url: &Url) -> Option<Self> {
        if url.scheme() != SCHEME {
            return None;
        }
        let host = url.host_str()?;
        Self::ALL.into_iter().find(|page| page.host() == host)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_round_trip_through_urls() {
        for page in InternalPage::ALL {
            assert_eq!(InternalPage::from_url(&page.url()), Some(page));
        }
        let web = Url::parse("https://settings/").unwrap();
        assert_eq!(InternalPage::from_url(&web), None);
        let unknown = Url::parse("rustrome://nope/").unwrap();
        assert_eq!(InternalPage::from_url(&unknown), None);
    }
}
