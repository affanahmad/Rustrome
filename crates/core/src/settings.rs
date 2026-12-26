//! User preferences.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::search::SearchEngine;
use crate::site::site_key;
use crate::zoom;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Startup {
    #[default]
    NewTab,
    ContinueSession,
    HomePage,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

/// Every field has a default, so that settings files from older versions keep working.
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(default)]
pub struct Settings {
    pub search_engine: SearchEngine,
    pub startup: Startup,
    pub home_page: String,
    pub show_home_button: bool,
    pub show_bookmarks_bar: bool,
    pub theme: ThemeChoice,
    pub download_directory: Option<PathBuf>,
    pub ask_where_to_save: bool,
    pub default_zoom: f32,
    /// Web features that Servo supports but does not turn on by default yet.
    pub experimental_features: bool,
    /// Serve pages to Firefox's remote developer tools.
    pub devtools_server: bool,
    site_zoom: BTreeMap<String, f32>,
    permissions: BTreeMap<String, BTreeMap<String, bool>>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: SearchEngine::default(),
            startup: Startup::default(),
            home_page: String::new(),
            show_home_button: false,
            show_bookmarks_bar: true,
            theme: ThemeChoice::default(),
            download_directory: None,
            ask_where_to_save: false,
            default_zoom: 1.0,
            experimental_features: true,
            devtools_server: false,
            site_zoom: BTreeMap::new(),
            permissions: BTreeMap::new(),
        }
    }
}

impl Settings {
    pub fn zoom_for(&self, url: &Url) -> f32 {
        site_key(url)
            .and_then(|site| self.site_zoom.get(&site).copied())
            .unwrap_or(self.default_zoom)
    }

    /// Remember a site's zoom. Choosing the default again forgets the site.
    pub fn set_zoom_for(&mut self, url: &Url, level: f32) {
        let Some(site) = site_key(url) else { return };
        if zoom::is_default(level / self.default_zoom) {
            self.site_zoom.remove(&site);
        } else {
            self.site_zoom.insert(site, level);
        }
    }

    /// A remembered answer to a permission question, if the user gave one.
    pub fn permission(&self, site: &str, feature: &str) -> Option<bool> {
        self.permissions.get(site)?.get(feature).copied()
    }

    pub fn set_permission(&mut self, site: &str, feature: &str, allowed: bool) {
        self.permissions
            .entry(site.to_owned())
            .or_default()
            .insert(feature.to_owned(), allowed);
    }

    pub fn permissions(&self) -> impl Iterator<Item = (&str, &str, bool)> {
        self.permissions.iter().flat_map(|(site, features)| {
            features
                .iter()
                .map(move |(feature, allowed)| (site.as_str(), feature.as_str(), *allowed))
        })
    }

    /// Keep only the refusals, which is what incognito windows start with.
    pub fn forget_allowed_permissions(&mut self) {
        self.permissions.retain(|_, features| {
            features.retain(|_, allowed| !*allowed);
            !features.is_empty()
        });
    }

    pub fn forget_permission(&mut self, site: &str, feature: &str) {
        if let Some(features) = self.permissions.get_mut(site) {
            features.remove(feature);
            if features.is_empty() {
                self.permissions.remove(site);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_and_partial_files_still_load() {
        let settings: Settings =
            serde_json::from_str(r#"{"search_engine":"bing","unknown":1}"#).unwrap();
        assert_eq!(settings.search_engine, SearchEngine::Bing);
        assert!(settings.show_bookmarks_bar);
        let round_trip: Settings =
            serde_json::from_str(&serde_json::to_string(&settings).unwrap()).unwrap();
        assert_eq!(round_trip, settings);
    }

    #[test]
    fn zoom_is_remembered_per_site() {
        let mut settings = Settings::default();
        let page = Url::parse("https://a.com/one").unwrap();
        let sibling = Url::parse("https://a.com/two").unwrap();
        settings.set_zoom_for(&page, 1.5);
        assert_eq!(settings.zoom_for(&sibling), 1.5);
        assert_eq!(
            settings.zoom_for(&Url::parse("https://b.com").unwrap()),
            1.0
        );
        settings.set_zoom_for(&page, 1.0);
        assert!(settings.site_zoom.is_empty());
    }

    #[test]
    fn permissions_can_be_forgotten() {
        let mut settings = Settings::default();
        settings.set_permission("https://a.com", "Location", false);
        assert_eq!(
            settings.permission("https://a.com", "Location"),
            Some(false)
        );
        assert_eq!(settings.permission("https://a.com", "Camera"), None);
        assert_eq!(settings.permissions().count(), 1);
        settings.forget_permission("https://a.com", "Location");
        assert_eq!(settings.permission("https://a.com", "Location"), None);
        assert!(settings.permissions.is_empty());
    }
}
