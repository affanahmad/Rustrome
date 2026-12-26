//! A profile: everything Rustrome remembers about one user.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::bookmarks::Bookmarks;
use crate::downloads::Download;
use crate::history::History;
use crate::session::Session;
use crate::settings::Settings;
use crate::storage;

const MAX_MESSAGE_BYTES: u64 = 64 * 1024;

pub struct Profile {
    directory: PathBuf,
    incognito: bool,
    pub settings: Settings,
    pub bookmarks: Bookmarks,
    pub history: History,
}

impl Profile {
    pub fn open(directory: &Path) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let history_path = directory.join("history.sqlite");
        let history = History::open(&history_path)
            .or_else(|error| {
                log::error!("Could not open {}: {error}", history_path.display());
                History::in_memory()
            })
            .map_err(io::Error::other)?;
        Ok(Self {
            incognito: false,
            settings: storage::load_or_default(&directory.join("settings.json")),
            bookmarks: storage::load_or_default(&directory.join("bookmarks.json")),
            history,
            directory: directory.to_owned(),
        })
    }

    /// Read the user's settings and bookmarks, but never write anything back.
    pub fn open_incognito(directory: &Path) -> io::Result<Self> {
        let mut settings: Settings = storage::load_or_default(&directory.join("settings.json"));
        settings.forget_allowed_permissions();
        Ok(Self {
            incognito: true,
            settings,
            bookmarks: storage::load_or_default(&directory.join("bookmarks.json")),
            history: History::in_memory().map_err(io::Error::other)?,
            directory: directory.to_owned(),
        })
    }

    pub fn is_incognito(&self) -> bool {
        self.incognito
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn save_settings(&self) {
        self.save("settings.json", &self.settings);
    }

    pub fn save_bookmarks(&self) {
        self.save("bookmarks.json", &self.bookmarks);
    }

    pub fn save_session(&self, session: &Session) {
        self.save("session.json", session);
    }

    pub fn load_session(&self) -> Session {
        if self.incognito {
            return Session::default();
        }
        storage::load_or_default(&self.directory.join("session.json"))
    }

    pub fn save_downloads(&self, downloads: &[Download]) {
        self.save("downloads.json", &downloads);
    }

    pub fn load_downloads(&self) -> Vec<Download> {
        if self.incognito {
            return Vec::new();
        }
        storage::load_or_default(&self.directory.join("downloads.json"))
    }

    fn save<T: Serialize>(&self, name: &str, value: &T) {
        if self.incognito {
            return;
        }
        let path = self.directory.join(name);
        if let Err(error) = storage::save(&path, value) {
            log::error!("Could not save {}: {error}", path.display());
        }
    }
}

/// The outcome of trying to become the one process that uses a profile.
pub enum Claim {
    Owner(ProfileLock),
    /// Another Rustrome already has the profile open, and was handed our message.
    Forwarded,
}

/// Keeps other processes from using the profile, and receives what they were asked to open.
///
/// Two processes writing to the same profile would overwrite each other's changes, so a
/// second launch passes its addresses to the first one over a loopback socket instead. The
/// secret in the profile directory keeps other users of the computer from doing the same.
pub struct ProfileLock {
    _lock: File,
    listener: TcpListener,
    secret: String,
}

impl ProfileLock {
    pub fn claim(directory: &Path, message: &str) -> io::Result<Claim> {
        fs::create_dir_all(directory)?;
        let lock = File::create(directory.join("lock"))?;
        let instance_path = directory.join("instance");
        // The owner may still be starting up, or just about to finish shutting down.
        for _ in 0..50 {
            match lock.try_lock() {
                Ok(()) => {
                    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
                    let secret = random_secret()?;
                    let port = listener.local_addr()?.port();
                    write_private(&instance_path, &format!("{port} {secret}"))?;
                    return Ok(Claim::Owner(ProfileLock {
                        _lock: lock,
                        listener,
                        secret,
                    }));
                }
                Err(TryLockError::WouldBlock) => {
                    if send(&instance_path, message).is_ok() {
                        return Ok(Claim::Forwarded);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(TryLockError::Error(error)) => return Err(error),
            }
        }
        Err(io::Error::other(
            "The profile is in use by another Rustrome that does not respond",
        ))
    }

    /// Call `handler` with each message, on a background thread.
    pub fn listen(&self, handler: impl Fn(String) + Send + 'static) -> io::Result<()> {
        let listener = self.listener.try_clone()?;
        let secret = self.secret.clone();
        std::thread::Builder::new()
            .name("instance-listener".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    if let Some(message) = receive(stream, &secret) {
                        handler(message);
                    }
                }
            })?;
        Ok(())
    }
}

fn send(instance_path: &Path, message: &str) -> io::Result<()> {
    let contents = fs::read_to_string(instance_path)?;
    let (port, secret) = contents
        .split_once(' ')
        .and_then(|(port, secret)| Some((port.parse::<u16>().ok()?, secret)))
        .ok_or_else(|| io::Error::other("malformed instance file"))?;
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(format!("{secret}\n{message}").as_bytes())?;
    stream.shutdown(std::net::Shutdown::Write)?;
    // Wait for the answer, so that a stale port does not swallow the message.
    let mut answer = [0; 2];
    stream.read_exact(&mut answer)?;
    if &answer != b"ok" {
        return Err(io::Error::other("unexpected answer"));
    }
    Ok(())
}

fn receive(mut stream: TcpStream, secret: &str) -> Option<String> {
    stream.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
    let mut text = String::new();
    (&stream)
        .take(MAX_MESSAGE_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let (given, message) = text.split_once('\n')?;
    if given != secret {
        log::warn!("Ignored a message that did not come from this user");
        return None;
    }
    stream.write_all(b"ok").ok()?;
    Some(message.to_owned())
}

fn write_private(path: &Path, contents: &str) -> io::Result<()> {
    let _ = fs::remove_file(path);
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(contents.as_bytes())
}

fn random_secret() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use url::Url;

    #[test]
    fn profiles_persist_and_incognito_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let page = Url::parse("https://a.com").unwrap();
        let mut profile = Profile::open(dir.path()).unwrap();
        profile.bookmarks.add("A", page.clone());
        profile.save_bookmarks();
        profile.history.record_visit(&page, true).unwrap();
        drop(profile);

        let mut incognito = Profile::open_incognito(dir.path()).unwrap();
        assert!(incognito.bookmarks.contains(&page));
        assert!(incognito.history.visits("", 5).unwrap().is_empty());
        incognito.history.record_visit(&page, true).unwrap();
        incognito.settings.show_home_button = true;
        incognito.save_settings();
        incognito.save_session(&Session::default());
        assert!(!dir.path().join("settings.json").exists());
        assert!(!dir.path().join("session.json").exists());

        let profile = Profile::open(dir.path()).unwrap();
        assert!(profile.bookmarks.contains(&page));
        assert_eq!(profile.history.visits("", 5).unwrap().len(), 1);
    }

    #[test]
    fn a_second_launch_is_forwarded_to_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::Owner(lock) = ProfileLock::claim(dir.path(), "").unwrap() else {
            panic!("the first claim must succeed");
        };
        let (sender, receiver) = channel();
        lock.listen(move |message| sender.send(message).unwrap())
            .unwrap();
        let second = ProfileLock::claim(dir.path(), "https://a.com\nhttps://b.com").unwrap();
        assert!(matches!(second, Claim::Forwarded));
        let message = receiver.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(message, "https://a.com\nhttps://b.com");
    }

    #[test]
    fn messages_need_the_secret() {
        let dir = tempfile::tempdir().unwrap();
        let Claim::Owner(lock) = ProfileLock::claim(dir.path(), "").unwrap() else {
            panic!("the first claim must succeed");
        };
        let (sender, receiver) = channel();
        lock.listen(move |message| sender.send(message).unwrap())
            .unwrap();
        let mut stream = TcpStream::connect(lock.listener.local_addr().unwrap()).unwrap();
        stream.write_all(b"wrong\nhttps://evil.com").unwrap();
        stream.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        assert_eq!(answer, "");
        assert!(receiver.recv_timeout(Duration::from_millis(100)).is_err());
    }
}
