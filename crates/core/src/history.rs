//! Browsing history, stored in SQLite.

use std::path::Path;

use rusqlite::{Connection, OptionalExtension, Result, Row, params, params_from_iter};
use url::Url;

const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS urls (
        id INTEGER PRIMARY KEY,
        url TEXT NOT NULL UNIQUE,
        title TEXT NOT NULL DEFAULT '',
        visit_count INTEGER NOT NULL DEFAULT 0,
        typed_count INTEGER NOT NULL DEFAULT 0,
        last_visit INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS visits (
        id INTEGER PRIMARY KEY,
        url_id INTEGER NOT NULL REFERENCES urls(id) ON DELETE CASCADE,
        time INTEGER NOT NULL
    );
    CREATE INDEX IF NOT EXISTS visits_by_time ON visits(time);
    CREATE INDEX IF NOT EXISTS visits_by_url ON visits(url_id);
";

/// A page, with totals over all of its visits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HistoryEntry {
    pub url: Url,
    pub title: String,
    pub visit_count: i64,
    pub last_visit: i64,
}

/// A single visit to a page.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Visit {
    pub id: i64,
    pub url: Url,
    pub title: String,
    pub time: i64,
}

pub struct History {
    connection: Connection,
}

impl History {
    pub fn open(path: &Path) -> Result<Self> {
        Self::with_connection(Connection::open(path)?)
    }

    /// History that disappears when the browser closes, as used by incognito windows.
    pub fn in_memory() -> Result<Self> {
        Self::with_connection(Connection::open_in_memory()?)
    }

    fn with_connection(connection: Connection) -> Result<Self> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.execute_batch(SCHEMA)?;
        Ok(Self { connection })
    }

    /// Whether visits to this kind of address belong in history at all.
    pub fn is_recordable(url: &Url) -> bool {
        matches!(url.scheme(), "http" | "https" | "file")
    }

    pub fn record_visit(&self, url: &Url, typed: bool) -> Result<()> {
        self.record_visit_at(url, typed, crate::now())
    }

    fn record_visit_at(&self, url: &Url, typed: bool, time: i64) -> Result<()> {
        if !Self::is_recordable(url) {
            return Ok(());
        }
        let transaction = self.connection.unchecked_transaction()?;
        let id: i64 = transaction.query_row(
            "INSERT INTO urls (url, visit_count, typed_count, last_visit) VALUES (?1, 1, ?2, ?3)
             ON CONFLICT(url) DO UPDATE SET
                 visit_count = visit_count + 1,
                 typed_count = typed_count + excluded.typed_count,
                 last_visit = MAX(last_visit, excluded.last_visit)
             RETURNING id",
            params![url.as_str(), i64::from(typed), time],
            |row| row.get(0),
        )?;
        transaction.execute(
            "INSERT INTO visits (url_id, time) VALUES (?1, ?2)",
            params![id, time],
        )?;
        transaction.commit()
    }

    pub fn set_title(&self, url: &Url, title: &str) -> Result<()> {
        self.connection.execute(
            "UPDATE urls SET title = ?2 WHERE url = ?1",
            params![url.as_str(), title],
        )?;
        Ok(())
    }

    /// The most recent visits that match every word of `query`, newest first.
    pub fn visits(&self, query: &str, limit: usize) -> Result<Vec<Visit>> {
        let (filter, mut values) = word_filter(query);
        values.push(limit.to_string());
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT visits.id, url, title, time FROM visits JOIN urls ON urls.id = url_id
             WHERE {filter} ORDER BY time DESC, visits.id DESC LIMIT CAST(? AS INTEGER)"
        ))?;
        let rows = statement.query_map(params_from_iter(values), |row| {
            Ok(parse_url(row, 1)?.map(|url| (row.get(0), url, row.get(2), row.get(3))))
        })?;
        let mut visits = Vec::new();
        for row in rows {
            if let Some((id, url, title, time)) = row? {
                visits.push(Visit {
                    id: id?,
                    url,
                    title: title?,
                    time: time?,
                });
            }
        }
        Ok(visits)
    }

    /// Pages to offer while the user types, best guess first.
    pub fn suggest(&self, query: &str, limit: usize) -> Vec<HistoryEntry> {
        let (filter, values) = word_filter(query);
        self.ranked(&filter, values, limit).unwrap_or_else(|error| {
            log::warn!("Could not read history suggestions: {error}");
            Vec::new()
        })
    }

    /// The pages visited most, at most one for each site, for the New Tab page.
    pub fn top_sites(&self, limit: usize) -> Vec<HistoryEntry> {
        let candidates = self
            .ranked("url LIKE 'http%'", Vec::new(), limit * 10)
            .unwrap_or_else(|error| {
                log::warn!("Could not read top sites: {error}");
                Vec::new()
            });
        let mut sites: Vec<HistoryEntry> = Vec::new();
        for entry in candidates {
            if sites.len() == limit {
                break;
            }
            if !sites.iter().any(|site| site.url.host() == entry.url.host()) {
                sites.push(entry);
            }
        }
        sites
    }

    /// Rank by frequency and recency. A visit the user typed counts for more than one that
    /// came from a link, and pages fade as the days pass since they were last seen.
    fn ranked(&self, filter: &str, values: Vec<String>, limit: usize) -> Result<Vec<HistoryEntry>> {
        let mut statement = self.connection.prepare_cached(&format!(
            "SELECT url, title, visit_count, last_visit FROM urls WHERE {filter}
             ORDER BY (visit_count + 3.0 * typed_count) / (1.0 + MAX(0, ? - last_visit) / 259200.0)
                 DESC, last_visit DESC
             LIMIT ?"
        ))?;
        let mut parameters: Vec<rusqlite::types::Value> =
            values.into_iter().map(Into::into).collect();
        parameters.push(crate::now().into());
        parameters.push((limit as i64).into());
        let rows = statement.query_map(params_from_iter(parameters), |row| {
            let Some(url) = parse_url(row, 0)? else {
                return Ok(None);
            };
            Ok(Some(HistoryEntry {
                url,
                title: row.get(1)?,
                visit_count: row.get(2)?,
                last_visit: row.get(3)?,
            }))
        })?;
        rows.filter_map(Result::transpose).collect()
    }

    pub fn delete_visit(&self, id: i64) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        let url_id: Option<i64> = transaction
            .query_row("SELECT url_id FROM visits WHERE id = ?1", [id], |row| {
                row.get(0)
            })
            .optional()?;
        if let Some(url_id) = url_id {
            transaction.execute("DELETE FROM visits WHERE id = ?1", [id])?;
            recount(&transaction, "id = ?1", [url_id])?;
        }
        transaction.commit()
    }

    /// Forget every visit made at or after `since`. Pass 0 to clear everything.
    /// Take back a visit that came to nothing, because the page could not be loaded.
    pub fn forget_latest_visit(&self, url: &Url) -> Result<()> {
        let latest: Option<i64> = self
            .connection
            .query_row(
                "SELECT visits.id FROM visits JOIN urls ON urls.id = url_id
                 WHERE url = ?1 ORDER BY time DESC, visits.id DESC LIMIT 1",
                [url.as_str()],
                |row| row.get(0),
            )
            .optional()?;
        latest.map_or(Ok(()), |id| self.delete_visit(id))
    }

    pub fn clear_since(&self, since: i64) -> Result<()> {
        let transaction = self.connection.unchecked_transaction()?;
        transaction.execute("DELETE FROM visits WHERE time >= ?1", [since])?;
        recount(&transaction, "last_visit >= ?1", [since])?;
        transaction.commit()?;
        // Return the freed pages, so that deleted addresses do not linger in the file.
        self.connection
            .execute_batch("VACUUM; PRAGMA wal_checkpoint(TRUNCATE);")
    }
}

/// Bring the totals in `urls` back in line after visits were deleted.
fn recount(connection: &Connection, filter: &str, parameters: [i64; 1]) -> Result<()> {
    connection.execute(
        &format!(
            "DELETE FROM urls WHERE {filter}
             AND NOT EXISTS (SELECT 1 FROM visits WHERE url_id = urls.id)"
        ),
        parameters,
    )?;
    connection.execute(
        &format!(
            "UPDATE urls SET
                 visit_count = (SELECT COUNT(*) FROM visits WHERE url_id = urls.id),
                 last_visit = (SELECT MAX(time) FROM visits WHERE url_id = urls.id)
             WHERE {filter}"
        ),
        parameters,
    )?;
    connection.execute(
        "UPDATE urls SET typed_count = visit_count WHERE typed_count > visit_count",
        [],
    )?;
    Ok(())
}

/// A row whose address no longer parses is skipped instead of failing the whole query.
fn parse_url(row: &Row<'_>, column: usize) -> Result<Option<Url>> {
    Ok(Url::parse(&row.get::<_, String>(column)?).ok())
}

/// A SQL condition that requires every word to appear in the title or the address.
fn word_filter(query: &str) -> (String, Vec<String>) {
    let mut conditions = vec!["1".to_owned()];
    let mut values = Vec::new();
    for word in query.split_whitespace() {
        let escaped = word
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_");
        conditions.push("(url LIKE ? ESCAPE '\\' OR title LIKE ? ESCAPE '\\')".to_owned());
        values.push(format!("%{escaped}%"));
        values.push(format!("%{escaped}%"));
    }
    (conditions.join(" AND "), values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn forgets_only_the_latest_visit() {
        let history = History::in_memory().unwrap();
        let page = url("https://a.com/");
        history.record_visit_at(&page, false, 10).unwrap();
        history.record_visit_at(&page, false, 20).unwrap();
        history.forget_latest_visit(&page).unwrap();
        let visits = history.visits("", 10).unwrap();
        assert_eq!(visits.iter().map(|v| v.time).collect::<Vec<_>>(), [10]);
        history.forget_latest_visit(&page).unwrap();
        history.forget_latest_visit(&page).unwrap();
        assert!(history.top_sites(10).is_empty());
    }

    #[test]
    fn records_and_searches_visits() {
        let history = History::in_memory().unwrap();
        history
            .record_visit_at(&url("https://a.com/"), false, 10)
            .unwrap();
        history
            .record_visit_at(&url("https://b.com/100%"), false, 20)
            .unwrap();
        history
            .record_visit_at(&url("https://a.com/"), true, 30)
            .unwrap();
        history
            .set_title(&url("https://a.com/"), "Alpha site")
            .unwrap();

        let visits = history.visits("", 10).unwrap();
        assert_eq!(
            visits.iter().map(|v| v.time).collect::<Vec<_>>(),
            [30, 20, 10]
        );
        assert_eq!(visits[0].title, "Alpha site");
        assert_eq!(history.visits("alpha a.com", 10).unwrap().len(), 2);
        assert_eq!(history.visits("alpha b.com", 10).unwrap().len(), 0);
        // LIKE wildcards in the query are matched literally.
        assert_eq!(history.visits("%", 10).unwrap().len(), 1);
        assert_eq!(history.visits("_", 10).unwrap().len(), 0);
        assert_eq!(history.visits("", 1).unwrap().len(), 1);
    }

    #[test]
    fn ignores_addresses_that_are_not_pages() {
        let history = History::in_memory().unwrap();
        for text in ["rustrome://newtab/", "about:blank", "data:text/html,secret"] {
            history.record_visit(&url(text), true).unwrap();
        }
        assert!(history.visits("", 10).unwrap().is_empty());
    }

    #[test]
    fn typed_and_recent_pages_rank_higher() {
        let history = History::in_memory().unwrap();
        let now = crate::now();
        let month = 30 * 24 * 3600;
        for _ in 0..5 {
            history
                .record_visit_at(&url("https://old.example/"), false, now - month)
                .unwrap();
        }
        history
            .record_visit_at(&url("https://linked.example/"), false, now)
            .unwrap();
        history
            .record_visit_at(&url("https://typed.example/"), true, now)
            .unwrap();
        let order: Vec<_> = history
            .suggest("example", 10)
            .into_iter()
            .map(|entry| entry.url.host_str().unwrap().to_owned())
            .collect();
        assert_eq!(order, ["typed.example", "linked.example", "old.example"]);
    }

    #[test]
    fn top_sites_lists_each_site_once() {
        let history = History::in_memory().unwrap();
        for path in ["a", "b", "c"] {
            history
                .record_visit(&url(&format!("https://one.example/{path}")), false)
                .unwrap();
        }
        history
            .record_visit(&url("https://two.example/"), false)
            .unwrap();
        history
            .record_visit(&url("file:///tmp/x.html"), false)
            .unwrap();
        assert_eq!(history.top_sites(8).len(), 2);
        assert_eq!(history.top_sites(1).len(), 1);
    }

    #[test]
    fn deleting_keeps_totals_consistent() {
        let history = History::in_memory().unwrap();
        let page = url("https://a.com/");
        history.record_visit_at(&page, true, 10).unwrap();
        history.record_visit_at(&page, true, 20).unwrap();
        history
            .record_visit_at(&url("https://b.com/"), false, 30)
            .unwrap();

        let newest_a = history.visits("a.com", 1).unwrap()[0].id;
        history.delete_visit(newest_a).unwrap();
        let entry = &history.suggest("a.com", 1)[0];
        assert_eq!((entry.visit_count, entry.last_visit), (1, 10));

        history.clear_since(25).unwrap();
        assert!(history.suggest("b.com", 1).is_empty());
        assert_eq!(history.suggest("a.com", 1).len(), 1);

        history.clear_since(0).unwrap();
        assert!(history.visits("", 10).unwrap().is_empty());
        assert!(history.suggest("", 10).is_empty());
    }

    #[test]
    fn clearing_removes_addresses_from_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("history.sqlite");
        let history = History::open(&path).unwrap();
        history
            .record_visit(&url("https://very-secret.example/"), false)
            .unwrap();
        history.clear_since(0).unwrap();
        drop(history);
        let contents = std::fs::read(&path).unwrap();
        let needle = b"very-secret";
        assert!(
            !contents
                .windows(needle.len())
                .any(|window| window == needle)
        );
        assert!(
            History::open(&path)
                .unwrap()
                .visits("", 5)
                .unwrap()
                .is_empty()
        );
    }
}
