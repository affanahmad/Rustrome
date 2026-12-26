//! Small helpers for keeping JSON documents on disk.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Load a JSON document, falling back to the default if it is missing.
///
/// A file that exists but cannot be parsed is moved aside rather than silently
/// overwritten on the next save, so that a user never loses data to a bad write.
pub fn load_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("Could not read {}: {error}", path.display());
            }
            return T::default();
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(value) => value,
        Err(error) => {
            let backup = path.with_extension("json.corrupt");
            log::warn!(
                "{} is not valid ({error}); keeping it as {}",
                path.display(),
                backup.display()
            );
            let _ = fs::rename(path, backup);
            T::default()
        }
    }
}

/// Write a JSON document atomically: a crash leaves either the old or the new version.
pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension("json.tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(&serde_json::to_vec_pretty(value)?)?;
    file.sync_all()?;
    fs::rename(&temporary, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/data.json");
        assert_eq!(load_or_default::<Vec<u32>>(&path), Vec::<u32>::new());
        save(&path, &vec![1u32, 2, 3]).unwrap();
        assert_eq!(load_or_default::<Vec<u32>>(&path), vec![1, 2, 3]);
        assert!(!path.with_extension("json.tmp").exists());
    }

    #[test]
    fn corrupt_files_are_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("data.json");
        fs::write(&path, b"{ not json").unwrap();
        assert_eq!(load_or_default::<Vec<u32>>(&path), Vec::<u32>::new());
        let backup = dir.path().join("data.json.corrupt");
        assert_eq!(fs::read(backup).unwrap(), b"{ not json");
    }
}
