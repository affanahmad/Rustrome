//! Downloading files.
//!
//! Servo has no download support, so Rustrome fetches files itself, on one thread per
//! download. Data goes to a `.part` file that is renamed once it is complete, which means
//! that a file with its real name is always a whole file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use ureq::Agent;
use ureq::http::{Response, StatusCode, header};
use ureq::tls::{RootCerts, TlsConfig};
use url::Url;

const PARTIAL_SUFFIX: &str = ".part";
const MAX_NAME_BYTES: usize = 200;
const MAX_REDIRECTS: usize = 10;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);

/// Addresses with these endings are saved instead of opened as a page.
const DOWNLOAD_ENDINGS: &[&str] = &[
    "7z", "apk", "appimage", "bin", "bz2", "cab", "crate", "deb", "dmg", "doc", "docx", "epub",
    "exe", "flatpak", "gz", "img", "iso", "jar", "msi", "odp", "ods", "odt", "pdf", "pkg", "ppt",
    "pptx", "rar", "rpm", "snap", "tar", "tgz", "torrent", "vsix", "whl", "xls", "xlsx", "xpi",
    "xz", "zip", "zst",
];

/// Whether a navigation to this address should become a download.
pub fn is_download_url(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https") {
        return false;
    }
    let name = url.path().rsplit('/').next().unwrap_or_default();
    name.rsplit_once('.').is_some_and(|(stem, ending)| {
        !stem.is_empty() && DOWNLOAD_ENDINGS.contains(&ending.to_ascii_lowercase().as_str())
    })
}

/// Whether the engine has no way to display a document of this type.
pub fn is_undisplayable(content_type: &str) -> bool {
    let essence = content_type.split(';').next().unwrap_or_default().trim();
    let Some((kind, subtype)) = essence.split_once('/') else {
        return false;
    };
    match kind {
        "text" | "image" | "audio" | "video" => false,
        "application" => {
            !(subtype.ends_with("+xml")
                || subtype.ends_with("+json")
                || matches!(
                    subtype,
                    "xml" | "json" | "javascript" | "ecmascript" | "x-javascript" | "ogg"
                ))
        }
        _ => true,
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadState {
    InProgress,
    Complete,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Download {
    pub id: u64,
    pub url: String,
    pub path: PathBuf,
    pub state: DownloadState,
    pub received: u64,
    pub total: Option<u64>,
    pub started: i64,
    /// Smoothed speed, in bytes per second.
    #[serde(skip)]
    pub speed: f64,
}

impl Download {
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// Progress from 0 to 1, if the server said how large the file is.
    pub fn fraction(&self) -> Option<f32> {
        let total = self.total.filter(|total| *total > 0)?;
        Some((self.received as f64 / total as f64).clamp(0.0, 1.0) as f32)
    }

    pub fn is_active(&self) -> bool {
        self.state == DownloadState::InProgress
    }
}

/// Everything needed to fetch a file the way the page would have.
#[derive(Clone, Debug)]
pub struct DownloadRequest {
    pub url: Url,
    /// The `Cookie` header for `url`. It is never sent to any other origin.
    pub cookies: Option<String>,
    pub referrer: Option<Url>,
    pub user_agent: String,
    /// The name from `<a download="…">`, if there was one.
    pub suggested_name: Option<String>,
    /// Save to exactly this path, because the user picked it in a dialog.
    pub destination: Option<PathBuf>,
}

enum Update {
    Named(PathBuf),
    Progress { received: u64, total: Option<u64> },
    Finished(PathBuf, u64),
    Failed(String),
    Cancelled,
}

type Waker = Arc<dyn Fn() + Send + Sync>;

pub struct Downloads {
    items: Vec<Download>,
    cancel_flags: Vec<(u64, Arc<AtomicBool>)>,
    speed_samples: Vec<(u64, Instant, u64)>,
    next_id: u64,
    sender: Sender<(u64, Update)>,
    receiver: Receiver<(u64, Update)>,
    waker: Waker,
}

impl Downloads {
    /// `waker` is called from download threads whenever [`Self::poll`] has news.
    pub fn new(mut items: Vec<Download>, waker: Waker) -> Self {
        for item in &mut items {
            // Whatever was running when the browser last closed is not running any more.
            if item.is_active() {
                item.state = DownloadState::Failed("Interrupted".into());
            }
        }
        let next_id = items.iter().map(|item| item.id).max().unwrap_or(0) + 1;
        let (sender, receiver) = channel();
        Self {
            items,
            cancel_flags: Vec::new(),
            speed_samples: Vec::new(),
            next_id,
            sender,
            receiver,
            waker,
        }
    }

    /// All downloads, oldest first.
    pub fn items(&self) -> &[Download] {
        &self.items
    }

    pub fn active_count(&self) -> usize {
        self.items.iter().filter(|item| item.is_active()).count()
    }

    pub fn start(&mut self, request: DownloadRequest, directory: &Path) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let provisional = request.destination.clone().unwrap_or_else(|| {
            directory.join(file_name(
                None,
                request.suggested_name.as_deref(),
                &request.url,
            ))
        });
        self.items.push(Download {
            id,
            url: shorten(request.url.as_str()),
            path: provisional,
            state: DownloadState::InProgress,
            received: 0,
            total: None,
            started: crate::now(),
            speed: 0.0,
        });
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel_flags.push((id, cancel.clone()));

        let directory = directory.to_owned();
        let sender = self.sender.clone();
        let waker = self.waker.clone();
        let spawned = thread::Builder::new()
            .name(format!("download-{id}"))
            .spawn(move || {
                let report = |update| {
                    let _ = sender.send((id, update));
                    waker();
                };
                let outcome = match transfer(&request, &directory, &cancel, &report) {
                    Ok((path, size)) => Update::Finished(path, size),
                    Err(Interruption::Cancelled) => Update::Cancelled,
                    Err(Interruption::Failed(reason)) => Update::Failed(reason),
                };
                report(outcome);
            });
        if let Err(error) = spawned {
            let _ = self.sender.send((id, Update::Failed(error.to_string())));
            (self.waker)();
        }
        id
    }

    pub fn cancel(&self, id: u64) {
        if let Some((_, flag)) = self.cancel_flags.iter().find(|(other, _)| *other == id) {
            flag.store(true, Ordering::Relaxed);
        }
    }

    /// Take a finished download off the list. The file itself is left alone.
    pub fn remove(&mut self, id: u64) {
        self.items.retain(|item| item.id != id || item.is_active());
    }

    pub fn clear_finished(&mut self) {
        self.items.retain(Download::is_active);
    }

    /// Apply news from the download threads. Returns the downloads that just ended.
    pub fn poll(&mut self) -> Vec<Download> {
        let mut ended = Vec::new();
        while let Ok((id, update)) = self.receiver.try_recv() {
            let Some(item) = self.items.iter_mut().find(|item| item.id == id) else {
                continue;
            };
            match update {
                Update::Named(path) => {
                    item.path = path;
                    continue;
                }
                Update::Progress { received, total } => {
                    item.received = received;
                    item.total = total;
                    update_speed(&mut self.speed_samples, item);
                    continue;
                }
                Update::Finished(path, size) => {
                    item.path = path;
                    item.received = size;
                    item.total = Some(size);
                    item.state = DownloadState::Complete;
                }
                Update::Failed(reason) => item.state = DownloadState::Failed(reason),
                Update::Cancelled => item.state = DownloadState::Cancelled,
            }
            item.speed = 0.0;
            ended.push(item.clone());
            self.cancel_flags.retain(|(other, _)| *other != id);
            self.speed_samples.retain(|(other, ..)| *other != id);
        }
        ended
    }
}

fn update_speed(samples: &mut Vec<(u64, Instant, u64)>, item: &mut Download) {
    let now = Instant::now();
    let Some(sample) = samples.iter_mut().find(|(id, ..)| *id == item.id) else {
        samples.push((item.id, now, item.received));
        return;
    };
    let elapsed = now.duration_since(sample.1).as_secs_f64();
    if elapsed < 0.5 {
        return;
    }
    let current = item.received.saturating_sub(sample.2) as f64 / elapsed;
    item.speed = if item.speed == 0.0 {
        current
    } else {
        item.speed * 0.7 + current * 0.3
    };
    *sample = (item.id, now, item.received);
}

/// `data:` URLs can be megabytes long; there is no point in keeping all of that.
fn shorten(url: &str) -> String {
    const LIMIT: usize = 2048;
    match url.char_indices().nth(LIMIT) {
        Some((end, _)) => format!("{}…", &url[..end]),
        None => url.to_owned(),
    }
}

enum Interruption {
    Cancelled,
    Failed(String),
}

impl From<io::Error> for Interruption {
    fn from(error: io::Error) -> Self {
        Interruption::Failed(match error.kind() {
            io::ErrorKind::StorageFull => "Not enough disk space".into(),
            io::ErrorKind::PermissionDenied => "No permission to write the file".into(),
            _ => error.to_string(),
        })
    }
}

fn transfer(
    request: &DownloadRequest,
    directory: &Path,
    cancel: &AtomicBool,
    report: &dyn Fn(Update),
) -> Result<(PathBuf, u64), Interruption> {
    let (mut source, total, header_name, final_url): (Box<dyn Read>, _, _, _) =
        match request.url.scheme() {
            "data" => {
                let bytes = decode_data_url(&request.url)?;
                let total = bytes.len() as u64;
                (
                    Box::new(io::Cursor::new(bytes)),
                    Some(total),
                    None,
                    request.url.clone(),
                )
            }
            "http" | "https" => {
                let (response, url) = fetch(request, cancel)?;
                let length = header_value(&response, header::CONTENT_LENGTH)
                    .and_then(|length| length.parse().ok());
                let name = header_value(&response, header::CONTENT_DISPOSITION)
                    .and_then(|value| content_disposition_name(&value));
                let body = response.into_body().into_reader();
                (Box::new(body), length, name, url)
            }
            scheme => {
                return Err(Interruption::Failed(format!(
                    "Cannot download {scheme}: addresses"
                )));
            }
        };

    let target = match &request.destination {
        Some(path) => Target::exact(path)?,
        None => {
            let name = file_name(
                header_name.as_deref(),
                request.suggested_name.as_deref(),
                &final_url,
            );
            fs::create_dir_all(directory)?;
            Target::unique(directory, &name)?
        }
    };
    report(Update::Named(target.path.clone()));

    let result = copy(&mut source, &target.file, total, cancel, report);
    let received = match result {
        Ok(received) => received,
        Err(interruption) => {
            let _ = fs::remove_file(&target.partial);
            return Err(interruption);
        }
    };
    let path = target.finish()?;
    Ok((path, received))
}

fn copy(
    source: &mut dyn Read,
    mut file: &File,
    total: Option<u64>,
    cancel: &AtomicBool,
    report: &dyn Fn(Update),
) -> Result<u64, Interruption> {
    let mut buffer = vec![0; 64 * 1024];
    let mut received = 0;
    let mut last_report = Instant::now();
    report(Update::Progress { received, total });
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(Interruption::Cancelled);
        }
        let count = match source.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(Interruption::Failed(format!("Network error: {error}"))),
        };
        file.write_all(&buffer[..count])?;
        received += count as u64;
        if last_report.elapsed() >= PROGRESS_INTERVAL {
            last_report = Instant::now();
            report(Update::Progress { received, total });
        }
    }
    if total.is_some_and(|total| received < total) {
        return Err(Interruption::Failed("The connection was lost".into()));
    }
    file.sync_all()?;
    Ok(received)
}

/// Where a download is written: first to `partial`, finally to `path`.
struct Target {
    path: PathBuf,
    partial: PathBuf,
    file: File,
    may_replace: bool,
}

impl Target {
    /// Pick a name that is free. `create_new` makes sure that no two downloads share one.
    fn unique(directory: &Path, name: &str) -> io::Result<Self> {
        for attempt in 0..10_000 {
            let path = directory.join(numbered(name, attempt));
            if path.exists() {
                continue;
            }
            let partial = with_partial_suffix(&path);
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&partial)
            {
                Ok(file) => {
                    return Ok(Self {
                        path,
                        partial,
                        file,
                        may_replace: false,
                    });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::other("Too many files with the same name"))
    }

    /// Use the path the user chose. They have already confirmed replacing what is there.
    fn exact(path: &Path) -> io::Result<Self> {
        let partial = with_partial_suffix(path);
        Ok(Self {
            path: path.to_owned(),
            file: File::create(&partial)?,
            partial,
            may_replace: true,
        })
    }

    fn finish(self) -> io::Result<PathBuf> {
        drop(self.file);
        let mut path = self.path;
        if !self.may_replace {
            // Something else may have taken the name while the download was running.
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let mut attempt = 0;
            while path.exists() {
                attempt += 1;
                path.set_file_name(numbered(&name, attempt));
            }
        }
        fs::rename(&self.partial, &path)?;
        Ok(path)
    }
}

fn with_partial_suffix(path: &Path) -> PathBuf {
    let mut partial = path.as_os_str().to_owned();
    partial.push(PARTIAL_SUFFIX);
    partial.into()
}

/// `("a.tar.gz", 2)` becomes `a (2).tar.gz`.
fn numbered(name: &str, attempt: usize) -> String {
    if attempt == 0 {
        return name.to_owned();
    }
    let lower = name.to_ascii_lowercase();
    let split = [".tar.gz", ".tar.xz", ".tar.bz2", ".tar.zst"]
        .iter()
        .find(|ending| lower.ends_with(*ending))
        .map(|ending| name.len() - ending.len())
        .or_else(|| name.rfind('.'))
        .filter(|index| *index > 0)
        .unwrap_or(name.len());
    let (stem, ending) = name.split_at(split);
    format!("{stem} ({attempt}){ending}")
}

fn decode_data_url(url: &Url) -> Result<Vec<u8>, Interruption> {
    let invalid = || Interruption::Failed("The data in the link is not valid".into());
    let parsed = data_url::DataUrl::process(url.as_str()).map_err(|_| invalid())?;
    let (bytes, _) = parsed.decode_to_vec().map_err(|_| invalid())?;
    Ok(bytes)
}

fn header_value<T>(response: &Response<T>, name: header::HeaderName) -> Option<String> {
    let value = response.headers().get(name)?;
    // Servers do send raw UTF-8 here, which `HeaderValue::to_str` would reject.
    Some(String::from_utf8_lossy(value.as_bytes()).into_owned())
}

fn agent() -> &'static Agent {
    static AGENT: OnceLock<Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        Agent::config_builder()
            // Redirects are followed by `fetch`, which decides who may see the cookies.
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(30)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .tls_config(
                TlsConfig::builder()
                    .root_certs(RootCerts::PlatformVerifier)
                    .build(),
            )
            .build()
            .into()
    })
}

fn fetch(
    request: &DownloadRequest,
    cancel: &AtomicBool,
) -> Result<(Response<ureq::Body>, Url), Interruption> {
    let mut url = request.url.clone();
    for _ in 0..=MAX_REDIRECTS {
        if cancel.load(Ordering::Relaxed) {
            return Err(Interruption::Cancelled);
        }
        let mut builder = agent()
            .get(url.as_str())
            .header(header::USER_AGENT, &request.user_agent)
            .header(header::ACCEPT, "*/*");
        if url.origin() == request.url.origin()
            && let Some(cookies) = &request.cookies
        {
            builder = builder.header(header::COOKIE, cookies);
        }
        if let Some(referrer) = request
            .referrer
            .as_ref()
            .and_then(|page| referrer_for(page, &url))
        {
            builder = builder.header(header::REFERER, referrer);
        }
        let response = builder.call().map_err(describe_error)?;
        let status = response.status();
        if status.is_redirection() && status != StatusCode::NOT_MODIFIED {
            let next = header_value(&response, header::LOCATION)
                .and_then(|location| url.join(&location).ok())
                .ok_or_else(|| Interruption::Failed("The server sent a broken redirect".into()))?;
            if !matches!(next.scheme(), "http" | "https") {
                return Err(Interruption::Failed(
                    "The server sent an unsafe redirect".into(),
                ));
            }
            url = next;
            continue;
        }
        return match status.as_u16() {
            200..=299 => Ok((response, url)),
            401 | 403 => Err(Interruption::Failed("The server refused access".into())),
            404 | 410 => Err(Interruption::Failed("The file was not found".into())),
            code => Err(Interruption::Failed(format!("Server error {code}"))),
        };
    }
    Err(Interruption::Failed("Too many redirects".into()))
}

/// The browser default, `strict-origin-when-cross-origin`.
fn referrer_for(page: &Url, target: &Url) -> Option<String> {
    if !matches!(page.scheme(), "http" | "https")
        || (page.scheme() == "https" && target.scheme() == "http")
    {
        return None;
    }
    if page.origin() != target.origin() {
        return Some(format!("{}/", page.origin().ascii_serialization()));
    }
    let mut referrer = page.clone();
    referrer.set_fragment(None);
    let _ = referrer.set_username("");
    let _ = referrer.set_password(None);
    Some(referrer.into())
}

fn describe_error(error: ureq::Error) -> Interruption {
    Interruption::Failed(match error {
        ureq::Error::HostNotFound => "The site could not be found".into(),
        ureq::Error::ConnectionFailed => "Could not connect to the site".into(),
        ureq::Error::Timeout(_) => "The site took too long to respond".into(),
        other => other.to_string(),
    })
}

/// Choose a file name: the server's choice first, then the page's, then the address.
pub fn file_name(from_header: Option<&str>, suggested: Option<&str>, url: &Url) -> String {
    let from_url = || {
        if !matches!(url.scheme(), "http" | "https") {
            return None;
        }
        let last = url.path_segments()?.rfind(|segment| !segment.is_empty())?;
        Some(percent_decode_str(last).decode_utf8_lossy().into_owned())
    };
    [
        from_header.map(str::to_owned),
        suggested.map(str::to_owned),
        from_url(),
    ]
    .into_iter()
    .flatten()
    .find_map(|name| sanitize(&name))
    .unwrap_or_else(|| "download".into())
}

/// Make a name that came from the network safe to use inside the download directory.
fn sanitize(name: &str) -> Option<String> {
    // Only the last component counts, whichever separator the server used.
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let mut clean: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' => '_',
            // Direction overrides can make "gpj.exe" look like "exe.jpg".
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // No hidden files, and Windows ignores trailing dots and spaces.
    clean = clean
        .trim_start_matches(['.', ' '])
        .trim_end_matches(['.', ' '])
        .to_owned();
    if clean.is_empty() {
        return None;
    }
    let stem = clean
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let is_device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if is_device {
        clean.insert(0, '_');
    }
    if clean.len() > MAX_NAME_BYTES {
        let ending = clean
            .rfind('.')
            .map(|index| clean[index..].to_owned())
            .filter(|ending| ending.len() <= 16)
            .unwrap_or_default();
        let mut end = MAX_NAME_BYTES - ending.len();
        while !clean.is_char_boundary(end) {
            end -= 1;
        }
        clean.truncate(end);
        clean.push_str(&ending);
    }
    Some(clean)
}

/// The file name in a `Content-Disposition` header. `filename*` wins over `filename`.
fn content_disposition_name(value: &str) -> Option<String> {
    let mut plain = None;
    for (key, value) in header_parameters(value) {
        match key.as_str() {
            "filename*" => {
                let mut parts = value.splitn(3, '\'');
                let charset = parts.next()?.to_ascii_lowercase();
                let encoded = parts.nth(1)?;
                let bytes: Vec<u8> = percent_decode_str(encoded).collect();
                return Some(if charset == "iso-8859-1" {
                    bytes.into_iter().map(char::from).collect()
                } else {
                    String::from_utf8_lossy(&bytes).into_owned()
                });
            }
            "filename" if plain.is_none() => plain = Some(value),
            _ => {}
        }
    }
    plain
}

/// Split `attachment; a=b; c="d;e"` into its parameters, honouring quotes and escapes.
fn header_parameters(header: &str) -> Vec<(String, String)> {
    let mut parameters = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    let mut characters = header.chars();
    let mut finish = |text: &mut String| {
        if let Some((key, value)) = text.split_once('=') {
            parameters.push((key.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
        text.clear();
    };
    while let Some(c) = characters.next() {
        match c {
            '"' => quoted = !quoted,
            '\\' if quoted => current.extend(characters.next()),
            ';' if !quoted => finish(&mut current),
            c => current.push(c),
        }
    }
    finish(&mut current);
    parameters
}

/// `1536` becomes `1.5 KB`.
pub fn format_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else {
        format!("{size:.1} {}", UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;
    use std::sync::Mutex;

    fn url(text: &str) -> Url {
        Url::parse(text).unwrap()
    }

    #[test]
    fn names_from_the_network_stay_in_the_directory() {
        let page = url("https://a.com/files/report%20final.pdf?x=1");
        assert_eq!(file_name(None, None, &page), "report final.pdf");
        assert_eq!(file_name(None, Some("mine.txt"), &page), "mine.txt");
        assert_eq!(
            file_name(Some("srv.txt"), Some("mine.txt"), &page),
            "srv.txt"
        );
        assert_eq!(file_name(Some("../../.bashrc"), None, &page), "bashrc");
        assert_eq!(file_name(Some("..\\..\\evil.exe"), None, &page), "evil.exe");
        assert_eq!(file_name(Some(".."), None, &page), "report final.pdf");
        assert_eq!(
            file_name(None, None, &url("https://a.com/x/..%2f..%2fetc")),
            "etc"
        );
        assert_eq!(file_name(None, None, &url("https://a.com/")), "download");
        assert_eq!(
            file_name(None, None, &url("data:text/plain,a/b")),
            "download"
        );
        assert_eq!(file_name(Some("con.txt"), None, &page), "_con.txt");
        assert_eq!(
            file_name(Some("a\u{202e}gpj.exe"), None, &page),
            "a_gpj.exe"
        );
        let long = format!("{}.tar", "é".repeat(400));
        let name = file_name(Some(&long), None, &page);
        assert!(name.len() <= MAX_NAME_BYTES && name.ends_with(".tar"));
    }

    #[test]
    fn parses_content_disposition() {
        let name = |value| content_disposition_name(value);
        assert_eq!(name("attachment").as_deref(), None);
        assert_eq!(name("attachment; filename=a.txt").as_deref(), Some("a.txt"));
        assert_eq!(
            name(r#"attachment; filename="a; \"b\".txt"; size=3"#).as_deref(),
            Some(r#"a; "b".txt"#)
        );
        assert_eq!(
            name("attachment; filename=x.txt; filename*=UTF-8''%e2%82%ac.txt").as_deref(),
            Some("€.txt")
        );
        assert_eq!(
            name("inline; FileName*=iso-8859-1'en'%A3.txt").as_deref(),
            Some("£.txt")
        );
    }

    #[test]
    fn decides_what_to_download() {
        assert!(is_download_url(&url("https://a.com/b/Setup.EXE?x=1")));
        assert!(is_download_url(&url("https://a.com/x.tar.gz")));
        assert!(!is_download_url(&url("https://a.com/x.html")));
        assert!(!is_download_url(&url("https://a.com/.zip")));
        assert!(!is_download_url(&url("https://example.zip/")));
        assert!(!is_download_url(&url("file:///tmp/a.zip")));
        assert!(is_undisplayable("application/zip"));
        assert!(is_undisplayable("application/octet-stream; charset=x"));
        assert!(is_undisplayable("font/woff2"));
        assert!(!is_undisplayable("application/xhtml+xml"));
        assert!(!is_undisplayable("text/html"));
        assert!(!is_undisplayable(""));
    }

    #[test]
    fn numbers_duplicates_before_the_ending() {
        assert_eq!(numbered("a.txt", 0), "a.txt");
        assert_eq!(numbered("a.txt", 1), "a (1).txt");
        assert_eq!(numbered("a.tar.gz", 2), "a (2).tar.gz");
        assert_eq!(numbered("README", 3), "README (3)");
        assert_eq!(format_size(10), "10 B");
        assert_eq!(format_size(1536), "1.5 KB");
    }

    /// Serve scripted responses, and record the requests that were made.
    fn serve(responses: Vec<String>) -> (Url, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = url(&format!("http://{}/", listener.local_addr().unwrap()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = requests.clone();
        thread::spawn(move || {
            for response in responses {
                let (stream, _) = listener.accept().unwrap();
                let mut head = String::new();
                for line in BufReader::new(&stream).lines() {
                    let line = line.unwrap();
                    if line.is_empty() {
                        break;
                    }
                    head.push_str(&line.to_ascii_lowercase());
                    head.push('\n');
                }
                log.lock().unwrap().push(head);
                let _ = (&stream).write_all(response.as_bytes());
            }
        });
        (base, requests)
    }

    fn request(url: Url) -> DownloadRequest {
        DownloadRequest {
            url,
            cookies: Some("session=secret".into()),
            referrer: None,
            user_agent: "test".into(),
            suggested_name: None,
            destination: None,
        }
    }

    fn run(request: DownloadRequest, directory: &Path) -> Download {
        let mut downloads = Downloads::new(Vec::new(), Arc::new(|| {}));
        downloads.start(request, directory);
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(ended) = downloads.poll().pop() {
                return ended;
            }
            thread::sleep(Duration::from_millis(5));
        }
        panic!("the download did not finish");
    }

    fn ok(headers: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n{headers}\r\n{body}",
            body.len()
        )
    }

    #[test]
    fn saves_files_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "original").unwrap();
        let header = "Content-Disposition: attachment; filename=a.txt\r\n";
        let (base, requests) = serve(vec![ok(header, "hello")]);
        let result = run(request(base), dir.path());
        assert_eq!(result.state, DownloadState::Complete);
        assert_eq!(result.path, dir.path().join("a (1).txt"));
        assert_eq!(fs::read_to_string(&result.path).unwrap(), "hello");
        assert_eq!(
            fs::read_to_string(dir.path().join("a.txt")).unwrap(),
            "original"
        );
        assert_eq!(
            fs::read_dir(dir.path()).unwrap().count(),
            2,
            "no .part file is left"
        );
        assert!(requests.lock().unwrap()[0].contains("cookie: session=secret"));
    }

    #[test]
    fn cookies_do_not_follow_redirects_to_other_origins() {
        let dir = tempfile::tempdir().unwrap();
        let (other, other_requests) = serve(vec![ok("", "data")]);
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nConnection: close\r\nContent-Length: 0\r\nLocation: {other}f.bin\r\n\r\n"
        );
        let (base, _) = serve(vec![redirect]);
        let result = run(request(base), dir.path());
        assert_eq!(result.state, DownloadState::Complete);
        assert_eq!(result.file_name(), "f.bin");
        assert!(!other_requests.lock().unwrap()[0].contains("cookie"));
    }

    #[test]
    fn failures_leave_nothing_behind() {
        let dir = tempfile::tempdir().unwrap();
        let truncated = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 100\r\n\r\nshort";
        let missing = "HTTP/1.1 404 Not Found\r\nConnection: close\r\nContent-Length: 0\r\n\r\n";
        let (base, _) = serve(vec![truncated.into(), missing.into()]);
        for _ in 0..2 {
            let result = run(request(base.clone()), dir.path());
            assert!(
                matches!(result.state, DownloadState::Failed(_)),
                "{result:?}"
            );
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn saves_data_urls_and_chosen_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut from_data = request(url("data:text/plain;base64,aGVsbG8="));
        from_data.suggested_name = Some("note.txt".into());
        let result = run(from_data.clone(), dir.path());
        assert_eq!(result.path, dir.path().join("note.txt"));
        from_data.destination = Some(dir.path().join("note.txt"));
        fs::write(dir.path().join("note.txt"), "old").unwrap();
        let result = run(from_data, dir.path());
        assert_eq!(fs::read_to_string(&result.path).unwrap(), "hello");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn referrers_do_not_reveal_more_than_browsers_do() {
        let page = url("https://a.com/private?q=1#x");
        assert_eq!(
            referrer_for(&page, &url("https://a.com/f")).unwrap(),
            "https://a.com/private?q=1"
        );
        assert_eq!(
            referrer_for(&page, &url("https://b.com/f")).unwrap(),
            "https://a.com/"
        );
        assert_eq!(referrer_for(&page, &url("http://a.com/f")), None);
        assert_eq!(
            referrer_for(&url("file:///x"), &url("https://a.com/")),
            None
        );
    }

    #[test]
    fn unfinished_downloads_are_marked_after_a_restart() {
        let item = Download {
            id: 7,
            url: "https://a.com/x".into(),
            path: "/tmp/x".into(),
            state: DownloadState::InProgress,
            received: 1,
            total: Some(2),
            started: 0,
            speed: 0.0,
        };
        assert_eq!(item.fraction(), Some(0.5));
        let mut downloads = Downloads::new(vec![item], Arc::new(|| {}));
        assert_eq!(downloads.active_count(), 0);
        downloads.clear_finished();
        assert!(downloads.items().is_empty());
    }
}
