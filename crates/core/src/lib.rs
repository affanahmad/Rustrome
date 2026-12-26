//! Browser logic that does not depend on a web engine or a GUI toolkit.
//!
//! Everything here can be built and tested in seconds, without compiling Servo.

pub mod bookmarks;
pub mod downloads;
pub mod history;
pub mod internal;
pub mod omnibox;
pub mod profile;
pub mod search;
pub mod session;
pub mod settings;
pub mod site;
pub mod storage;
pub mod zoom;

/// Seconds since the Unix epoch.
pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
