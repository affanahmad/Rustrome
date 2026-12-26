//! Which windows and tabs were open, so that they can be opened again.

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct SessionTab {
    pub url: Url,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct SessionWindow {
    pub tabs: Vec<SessionTab>,
    #[serde(default)]
    pub active: usize,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct Session {
    pub windows: Vec<SessionWindow>,
}

impl Session {
    pub fn is_empty(&self) -> bool {
        self.windows.iter().all(|window| window.tabs.is_empty())
    }
}

/// Recently closed tabs, for Ctrl+Shift+T.
#[derive(Debug, Default)]
pub struct ClosedTabs {
    tabs: Vec<(SessionTab, usize)>,
}

impl ClosedTabs {
    const LIMIT: usize = 25;

    pub fn push(&mut self, tab: SessionTab, position: usize) {
        self.tabs.push((tab, position));
        if self.tabs.len() > Self::LIMIT {
            self.tabs.remove(0);
        }
    }

    /// The tab closed last, and where in the tab strip it was.
    pub fn pop(&mut self) -> Option<(SessionTab, usize)> {
        self.tabs.pop()
    }

    pub fn is_empty(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn clear(&mut self) {
        self.tabs.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closed_tabs_come_back_newest_first() {
        let mut closed = ClosedTabs::default();
        for index in 0..30 {
            let tab = SessionTab {
                url: Url::parse(&format!("https://a.com/{index}")).unwrap(),
                title: String::new(),
                pinned: false,
            };
            closed.push(tab, index);
        }
        assert_eq!(closed.pop().unwrap().1, 29);
        let remaining = std::iter::from_fn(|| closed.pop()).count();
        assert_eq!(remaining, ClosedTabs::LIMIT - 1);
        assert!(closed.is_empty());
    }
}
