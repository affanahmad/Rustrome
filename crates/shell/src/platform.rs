//! Handing things over to the operating system.

use std::path::{Path, PathBuf};

/// Open a file or link with whichever application the system uses for it.
pub fn open_externally(target: &str) {
    if let Err(error) = open::that_detached(target) {
        log::error!("Could not open {target}: {error}");
    }
}

/// Show a file in the system's file manager.
pub fn show_in_folder(path: &Path) {
    #[cfg(target_os = "macos")]
    let result = std::process::Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map(drop);
    #[cfg(target_os = "windows")]
    let result = std::process::Command::new("explorer")
        .arg("/select,")
        .arg(path)
        .spawn()
        .map(drop);
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let result = open::that_detached(path.parent().unwrap_or(path));
    if let Err(error) = result {
        log::error!("Could not show {}: {error}", path.display());
    }
}

pub fn default_download_directory() -> PathBuf {
    dirs::download_dir()
        .or_else(|| dirs::home_dir().map(|home| home.join("Downloads")))
        .unwrap_or_else(std::env::temp_dir)
}

pub fn default_profile_directory() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("rustrome")
        .join("Default")
}
