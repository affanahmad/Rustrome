//! Search engines offered in settings.

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SearchEngine {
    #[default]
    Google,
    Bing,
    DuckDuckGo,
    Brave,
    Ecosia,
    Wikipedia,
}

impl SearchEngine {
    pub const ALL: [SearchEngine; 6] = [
        SearchEngine::Google,
        SearchEngine::Bing,
        SearchEngine::DuckDuckGo,
        SearchEngine::Brave,
        SearchEngine::Ecosia,
        SearchEngine::Wikipedia,
    ];

    pub fn name(self) -> &'static str {
        match self {
            SearchEngine::Google => "Google",
            SearchEngine::Bing => "Bing",
            SearchEngine::DuckDuckGo => "DuckDuckGo",
            SearchEngine::Brave => "Brave Search",
            SearchEngine::Ecosia => "Ecosia",
            SearchEngine::Wikipedia => "Wikipedia",
        }
    }

    fn endpoint(self) -> (&'static str, &'static str) {
        match self {
            SearchEngine::Google => ("https://www.google.com/search", "q"),
            SearchEngine::Bing => ("https://www.bing.com/search", "q"),
            SearchEngine::DuckDuckGo => ("https://duckduckgo.com/", "q"),
            SearchEngine::Brave => ("https://search.brave.com/search", "q"),
            SearchEngine::Ecosia => ("https://www.ecosia.org/search", "q"),
            SearchEngine::Wikipedia => ("https://en.wikipedia.org/w/index.php", "search"),
        }
    }

    pub fn search_url(self, query: &str) -> Url {
        let (base, parameter) = self.endpoint();
        let mut url = Url::parse(base).expect("search endpoints are valid URLs");
        url.query_pairs_mut().append_pair(parameter, query);
        url
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries_are_escaped() {
        let url = SearchEngine::Google.search_url("c++ & rust?");
        assert_eq!(
            url.as_str(),
            "https://www.google.com/search?q=c%2B%2B+%26+rust%3F"
        );
        for engine in SearchEngine::ALL {
            assert_eq!(engine.search_url("a").scheme(), "https");
        }
    }
}
