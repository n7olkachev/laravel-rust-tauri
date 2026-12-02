//! OS app-data directory layout, persisted `APP_KEY`, and desktop environment wiring.
//!
//! Packaged desktop applications often run from a read-only bundle directory (such as
//! `/Applications/MyApp.app` on macOS or `C:\Program Files\MyApp` on Windows). [`DesktopPaths`]
//! prepares a writable per-user app-data directory, persists an automatically generated `APP_KEY`
//! across launches, and constructs safe SQLite URLs even when the OS directory contains spaces
//! (such as `Library/Application Support`).

use std::fs;
use std::path::{Path, PathBuf};

use laravel::crypt::{Cipher, Encrypter};
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};

use crate::error::{Result, TauriError};

/// Characters encoded in SQLite file URLs so spaces (for example `Application Support`) and
/// reserved query/fragment characters round-trip cleanly through `SQLx`.
const SQLITE_PATH_ENCODE_SET: &AsciiSet = &CONTROLS.add(b' ').add(b'#').add(b'?').add(b'%');

/// Writable per-user directories prepared for a desktop Laravel application.
#[derive(Debug, Clone)]
pub struct DesktopPaths {
    /// Root OS app-data directory.
    pub data_dir: PathBuf,
    /// Storage root (`<data_dir>/storage`).
    pub storage_dir: PathBuf,
    /// App files directory (`<data_dir>/storage/app`).
    pub app_storage_dir: PathBuf,
    /// Log files directory (`<data_dir>/storage/logs`).
    pub logs_dir: PathBuf,
    /// Persisted `APP_KEY` file (`<data_dir>/.app_key`).
    pub app_key_file: PathBuf,
    /// Optional SQLite database file path.
    pub sqlite_file: Option<PathBuf>,
}

impl DesktopPaths {
    /// Prepare the desktop storage directory layout under `data_dir`.
    pub fn prepare(data_dir: impl Into<PathBuf>, sqlite_name: Option<&str>) -> Result<Self> {
        let data_dir = data_dir.into();
        let storage_dir = data_dir.join("storage");
        let app_storage_dir = storage_dir.join("app");
        let logs_dir = storage_dir.join("logs");
        let app_key_file = data_dir.join(".app_key");

        let sqlite_file = sqlite_name.map(|name| {
            let candidate = PathBuf::from(name);
            if candidate.is_absolute() {
                candidate
            } else {
                data_dir.join(candidate)
            }
        });

        for dir in [&data_dir, &storage_dir, &app_storage_dir, &logs_dir] {
            create_dir(dir)?;
        }
        if let Some(sqlite) = &sqlite_file
            && let Some(parent) = sqlite.parent()
        {
            create_dir(parent)?;
        }

        Ok(Self {
            data_dir,
            storage_dir,
            app_storage_dir,
            logs_dir,
            app_key_file,
            sqlite_file,
        })
    }

    /// Load the persisted `APP_KEY`, or generate and persist a fresh AES-256-CBC key on first launch.
    pub fn load_or_create_app_key(&self) -> Result<String> {
        if self.app_key_file.exists() {
            let existing = fs::read_to_string(&self.app_key_file).map_err(|source| TauriError::Storage {
                path: self.app_key_file.clone(),
                source,
            })?;
            let trimmed = existing.trim();
            if !trimmed.is_empty() {
                return Ok(trimmed.to_owned());
            }
        }

        let key = Encrypter::generate_key(Cipher::Aes256Cbc);
        write_secret_file(&self.app_key_file, &key)?;
        Ok(key)
    }

    /// Build the `SQLx`-compatible SQLite connection URL (`sqlite://...?mode=rwc`) if SQLite was
    /// configured.
    #[must_use]
    pub fn sqlite_url(&self) -> Option<String> {
        self.sqlite_file.as_deref().map(sqlite_url_for_path)
    }
}

/// Convert a local filesystem path into a `SQLx`-compatible `sqlite://...?mode=rwc` URL.
///
/// Handles spaces (such as macOS `Application Support`) and Windows drive letters cleanly:
/// `SQLx` strips the `sqlite://` prefix verbatim, so `/Users/...` becomes `sqlite:///Users/...`
/// while `C:\Users\...` becomes `sqlite://C:/Users/...` (preserving `Path::is_absolute()` on
/// Windows).
#[must_use]
pub fn sqlite_url_for_path(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let encoded = utf8_percent_encode(&raw, SQLITE_PATH_ENCODE_SET).to_string();
    format!("sqlite://{encoded}?mode=rwc")
}

fn create_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path).map_err(|source| TauriError::Storage {
        path: path.to_path_buf(),
        source,
    })
}

fn write_secret_file(path: &Path, contents: &str) -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt as _;

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(path)
            .map_err(|source| TauriError::Storage {
                path: path.to_path_buf(),
                source,
            })?;
        file.write_all(contents.as_bytes())
            .map_err(|source| TauriError::Storage {
                path: path.to_path_buf(),
                source,
            })?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::write(path, contents).map_err(|source| TauriError::Storage {
            path: path.to_path_buf(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_app_key_across_calls() {
        let dir = tempfile::tempdir().unwrap();
        let spaced = dir.path().join("Application Support").join("com.example.desknotes");
        let paths = DesktopPaths::prepare(&spaced, Some("notes.sqlite")).unwrap();

        let first = paths.load_or_create_app_key().unwrap();
        let second = paths.load_or_create_app_key().unwrap();
        assert_eq!(first, second);
        assert!(first.starts_with("base64:"));
        assert!(paths.storage_dir.is_dir());
        assert!(paths.logs_dir.is_dir());

        let url = paths.sqlite_url().unwrap();
        assert!(url.contains("Application%20Support"));
        assert!(url.ends_with("notes.sqlite?mode=rwc"));
    }

    #[test]
    fn encodes_windows_style_paths() {
        let url = sqlite_url_for_path(Path::new(r"C:\Users\Nikita\App Data\notes.sqlite"));
        assert_eq!(url, "sqlite://C:/Users/Nikita/App%20Data/notes.sqlite?mode=rwc");
    }
}
