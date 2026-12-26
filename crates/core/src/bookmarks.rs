//! Bookmarks, in the order the user arranged them.

use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Bookmark {
    pub id: u64,
    pub title: String,
    pub url: Url,
    pub added: i64,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Bookmarks {
    entries: Vec<Bookmark>,
}

impl Bookmarks {
    pub fn entries(&self) -> &[Bookmark] {
        &self.entries
    }

    pub fn contains(&self, url: &Url) -> bool {
        self.entries.iter().any(|bookmark| bookmark.url == *url)
    }

    /// Add a bookmark, or retitle the one that already points at this address.
    pub fn add(&mut self, title: &str, url: Url) -> u64 {
        let title = match title.trim() {
            "" => url.to_string(),
            title => title.to_owned(),
        };
        if let Some(existing) = self.entries.iter_mut().find(|other| other.url == url) {
            existing.title = title;
            return existing.id;
        }
        let id = self.entries.iter().map(|other| other.id).max().unwrap_or(0) + 1;
        self.entries.push(Bookmark {
            id,
            title,
            url,
            added: crate::now(),
        });
        id
    }

    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|bookmark| bookmark.id != id);
    }

    pub fn remove_url(&mut self, url: &Url) {
        self.entries.retain(|bookmark| bookmark.url != *url);
    }

    pub fn edit(&mut self, id: u64, title: &str, url: Url) {
        if let Some(bookmark) = self.entries.iter_mut().find(|other| other.id == id) {
            bookmark.title = title.trim().to_owned();
            bookmark.url = url;
        }
    }

    /// Move a bookmark so that it ends up at `position` in the list.
    pub fn move_to(&mut self, id: u64, position: usize) {
        if let Some(from) = self.entries.iter().position(|other| other.id == id) {
            let bookmark = self.entries.remove(from);
            self.entries
                .insert(position.min(self.entries.len()), bookmark);
        }
    }

    /// Bookmarks whose title or address contains every word of the query.
    pub fn search<'a>(&'a self, query: &str) -> impl Iterator<Item = &'a Bookmark> + use<'a> {
        let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
        self.entries.iter().filter(move |bookmark| {
            let title = bookmark.title.to_lowercase();
            let url = bookmark.url.as_str().to_lowercase();
            words
                .iter()
                .all(|word| title.contains(word.as_str()) || url.contains(word.as_str()))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn adding_twice_updates_the_title() {
        let mut bookmarks = Bookmarks::default();
        let first = bookmarks.add("A", url("https://a.com"));
        assert_eq!(bookmarks.add("A renamed", url("https://a.com")), first);
        assert_eq!(bookmarks.entries().len(), 1);
        assert_eq!(bookmarks.entries()[0].title, "A renamed");
        bookmarks.add("  ", url("https://b.com"));
        assert_eq!(bookmarks.entries()[1].title, "https://b.com/");
    }

    #[test]
    fn ids_stay_unique_after_removal() {
        let mut bookmarks = Bookmarks::default();
        let a = bookmarks.add("A", url("https://a.com"));
        let b = bookmarks.add("B", url("https://b.com"));
        bookmarks.remove(a);
        assert_ne!(bookmarks.add("C", url("https://c.com")), b);
    }

    #[test]
    fn reorders_and_searches() {
        let mut bookmarks = Bookmarks::default();
        for name in ["one", "two", "three"] {
            bookmarks.add(name, url(&format!("https://{name}.example")));
        }
        let titles = |b: &Bookmarks| -> Vec<String> {
            b.entries().iter().map(|e| e.title.clone()).collect()
        };
        let three = bookmarks.entries()[2].id;
        bookmarks.move_to(three, 0);
        assert_eq!(titles(&bookmarks), ["three", "one", "two"]);
        bookmarks.move_to(three, 99);
        assert_eq!(titles(&bookmarks), ["one", "two", "three"]);
        assert_eq!(bookmarks.search("TWO example").count(), 1);
        assert_eq!(bookmarks.search("two missing").count(), 0);
    }
}
