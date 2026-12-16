//! Filesystem and platform-directory helpers.

use std::io;
use std::path::{Path, PathBuf};

use directories::ProjectDirs;

const QUALIFIER: &str = "dev";
const ORGANIZATION: &str = "kirin";
const APPLICATION: &str = "kirin";

fn project_dirs() -> Option<ProjectDirs> {
    ProjectDirs::from(QUALIFIER, ORGANIZATION, APPLICATION)
}

/// `~/.config/kirin` (or the platform equivalent).
pub fn config_dir() -> PathBuf {
    project_dirs()
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".config/kirin"))
}

/// `~/.local/share/kirin` (or the platform equivalent).
pub fn state_dir() -> PathBuf {
    project_dirs()
        .map(|d| d.data_local_dir().to_path_buf())
        .unwrap_or_else(|| PathBuf::from(".local/share/kirin"))
}

/// `~/.local/state/kirin` (falls back to the data directory).
pub fn log_dir() -> PathBuf {
    project_dirs()
        .map(|d| {
            if d.state_dir().is_some() {
                d.state_dir().unwrap().to_path_buf()
            } else {
                d.data_local_dir().to_path_buf()
            }
        })
        .unwrap_or_else(|| state_dir())
}

/// The user's download directory, or `~/Downloads` as a fallback.
pub fn default_download_dir() -> PathBuf {
    directories::UserDirs::new()
        .and_then(|d| d.download_dir().map(Path::to_path_buf))
        .or_else(|| directories::UserDirs::new().map(|d| d.home_dir().join("Downloads")))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Expand a leading `~` to the user's home directory.
pub fn expand_tilde(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if raw == "~" {
        return home_dir();
    }
    if let Some(rest) = raw.strip_prefix("~/") {
        return home_dir().join(rest);
    }
    path.to_path_buf()
}

/// Collapse `$HOME` back to `~` for display.
pub fn contract_tilde(path: &Path) -> String {
    let home = home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The user's home directory.
pub fn home_dir() -> PathBuf {
    directories::UserDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Create a directory and every missing parent.
pub fn ensure_dir(path: &Path) -> io::Result<()> {
    std::fs::create_dir_all(path)
}

/// Pick a non-conflicting path by appending ` (n)` before the extension.
pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let parent = path.parent().unwrap_or(Path::new("."));
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "download".to_string());
    let ext = path.extension().map(|s| s.to_string_lossy().into_owned());
    for n in 1..10_000u32 {
        let name = match &ext {
            Some(ext) => format!("{stem} ({n}).{ext}"),
            None => format!("{stem} ({n})"),
        };
        let candidate = parent.join(name);
        if !candidate.exists() {
            return candidate;
        }
    }
    path.to_path_buf()
}

/// Free space on the filesystem holding `path`, in bytes.
pub fn available_space(path: &Path) -> Option<u64> {
    fs2::available_space(path).ok()
}

/// Write a file atomically (write to a sibling temp file, then rename).
pub fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        ensure_dir(parent)?;
    }
    let tmp = path.with_extension(format!(
        "{}.tmp",
        path.extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_default()
    ));
    std::fs::write(&tmp, contents)?;
    std::fs::rename(&tmp, path)
}

/// Best-effort removal of a partial file and its aria2 control file.
pub fn remove_partial(path: &Path) {
    let _ = std::fs::remove_file(path);
    let control = PathBuf::from(format!("{}.aria2", path.display()));
    let _ = std::fs::remove_file(control);
}

/// A short, stable host label for a URL (`example.com`).
pub fn host_label(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_else(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tilde_expands_and_contracts() {
        let home = home_dir();
        assert_eq!(expand_tilde(Path::new("~/Downloads")), home.join("Downloads"));
        assert_eq!(contract_tilde(&home.join("Downloads")), "~/Downloads");
    }

    #[test]
    fn unique_path_finds_a_free_name() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("file.txt");
        std::fs::write(&first, b"x").unwrap();
        assert_eq!(unique_path(&first), dir.path().join("file (1).txt"));
    }

    #[test]
    fn atomic_write_creates_parents() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/config.toml");
        write_atomic(&path, b"hello").unwrap();
        assert_eq!(std::fs::read_to_string(path).unwrap(), "hello");
    }
}
