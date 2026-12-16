//! Engine discovery and identity verification.
//!
//! `hydra` on Linux is often THC-Hydra, a password auditor. Running the wrong
//! binary in download mode is never acceptable, so detection verifies the
//! `--version` and `--help` output before an engine is offered in the UI.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::backend::process::run_capture;
use crate::backend::{BackendKind, InstalledBackend};

/// The result of looking for one engine.
#[derive(Debug, Clone)]
pub enum BackendStatus {
    Ready(InstalledBackend),
    NotFound {
        kind: BackendKind,
        checked: Vec<String>,
    },
    Rejected {
        kind: BackendKind,
        path: PathBuf,
        reason: String,
    },
}

impl BackendStatus {
    pub fn kind(&self) -> BackendKind {
        match self {
            BackendStatus::Ready(b) => b.kind,
            BackendStatus::NotFound { kind, .. } => *kind,
            BackendStatus::Rejected { kind, .. } => *kind,
        }
    }

    pub fn is_ready(&self) -> bool {
        matches!(self, BackendStatus::Ready(_))
    }

    pub fn installed(&self) -> Option<&InstalledBackend> {
        match self {
            BackendStatus::Ready(b) => Some(b),
            _ => None,
        }
    }

    /// One-line status for the header and the picker.
    pub fn label(&self) -> String {
        match self {
            BackendStatus::Ready(b) => format!("{} ✓", b.version_short()),
            BackendStatus::NotFound { .. } => "not installed".to_string(),
            BackendStatus::Rejected { reason, .. } => format!("rejected: {reason}"),
        }
    }

    pub fn hint(&self) -> String {
        match self {
            BackendStatus::Ready(b) => b.path.display().to_string(),
            BackendStatus::NotFound { kind, .. } => match kind {
                BackendKind::Aria2c => "install aria2 (pacman -S aria2 / apt install aria2)".into(),
                BackendKind::Hydra => {
                    "install Hydra Download Manager (CLI) from github.com/ja7ad/hydra".into()
                }
            },
            BackendStatus::Rejected { reason, .. } => reason.clone(),
        }
    }
}

/// Look for one engine, starting with an explicitly configured path.
pub async fn detect(kind: BackendKind, custom_path: Option<&Path>) -> BackendStatus {
    let mut checked = Vec::new();

    if let Some(path) = custom_path {
        checked.push(path.display().to_string());
        if !path.exists() {
            return BackendStatus::NotFound { kind, checked };
        }
        return verify(kind, path).await;
    }

    for name in kind.binaries() {
        checked.push((*name).to_string());
        let Ok(path) = which::which(name) else {
            continue;
        };
        // A rejected `hydra` must not stop us from trying `hya`, and vice versa.
        match verify(kind, &path).await {
            BackendStatus::Rejected {
                kind,
                path,
                reason,
            } => {
                // Keep looking, but remember the rejection if nothing else works.
                tracing::warn!(path = %path.display(), %reason, kind = kind.id(), "engine candidate rejected");
                if *name == kind.binaries().last().copied().unwrap_or(*name) {
                    return BackendStatus::Rejected {
                        kind,
                        path,
                        reason,
                    };
                }
            }
            status => return status,
        }
    }

    BackendStatus::NotFound { kind, checked }
}

/// Detect both engines concurrently.
pub async fn detect_all(
    aria2c_path: Option<&Path>,
    hydra_path: Option<&Path>,
) -> Vec<BackendStatus> {
    let (aria2, hydra) = tokio::join!(
        detect(BackendKind::Aria2c, aria2c_path),
        detect(BackendKind::Hydra, hydra_path)
    );
    vec![aria2, hydra]
}

async fn verify(kind: BackendKind, path: &Path) -> BackendStatus {
    let version_output = match run_capture(path, &["--version"], Duration::from_secs(5)).await {
        Ok(text) => text,
        Err(err) => {
            return BackendStatus::Rejected {
                kind,
                path: path.to_path_buf(),
                reason: format!("could not run --version: {err}"),
            }
        }
    };

    match kind {
        BackendKind::Aria2c => verify_aria2(path, &version_output),
        BackendKind::Hydra => verify_hydra(path, &version_output).await,
    }
}

fn verify_aria2(path: &Path, version_output: &str) -> BackendStatus {
    let lower = version_output.to_ascii_lowercase();
    if !lower.contains("aria2 version") {
        return BackendStatus::Rejected {
            kind: BackendKind::Aria2c,
            path: path.to_path_buf(),
            reason: "output of --version is not aria2".to_string(),
        };
    }
    let version = version_output
        .lines()
        .find(|l| l.to_ascii_lowercase().contains("aria2 version"))
        .unwrap_or("aria2")
        .trim()
        .to_string();
    BackendStatus::Ready(InstalledBackend {
        kind: BackendKind::Aria2c,
        path: path.to_path_buf(),
        version,
    })
}

async fn verify_hydra(path: &Path, version_output: &str) -> BackendStatus {
    let lower = version_output.to_ascii_lowercase();
    if lower.contains("van hauser") || lower.contains("thc") {
        return BackendStatus::Rejected {
            kind: BackendKind::Hydra,
            path: path.to_path_buf(),
            reason: "this is THC-Hydra (password auditor), not Hydra Download Manager".to_string(),
        };
    }

    // Version strings are not a contract; the help surface is. These two flags
    // exist only in Hydra Download Manager.
    let help = match run_capture(path, &["--help"], Duration::from_secs(5)).await {
        Ok(text) => text,
        Err(err) => {
            return BackendStatus::Rejected {
                kind: BackendKind::Hydra,
                path: path.to_path_buf(),
                reason: format!("could not read --help: {err}"),
            }
        }
    };
    let help_lower = help.to_ascii_lowercase();
    let looks_like_hdm =
        help_lower.contains("--spider") && help_lower.contains("--parallel-max")
            || help_lower.contains("download manager")
            || help_lower.contains("hydra download");
    if !looks_like_hdm {
        return BackendStatus::Rejected {
            kind: BackendKind::Hydra,
            path: path.to_path_buf(),
            reason: "help output has no Hydra Download Manager markers".to_string(),
        };
    }

    let version = version_output
        .lines()
        .map(str::trim)
        .find(|l| l.to_ascii_lowercase().contains("hydra") || l.chars().any(|c| c.is_ascii_digit()))
        .unwrap_or("hydra")
        .to_string();

    BackendStatus::Ready(InstalledBackend {
        kind: BackendKind::Hydra,
        path: path.to_path_buf(),
        version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_thc_hydra() {
        let out = "Hydra v9.5 (c) 2023 by van Hauser/THC - Please do not use in military...";
        let status = futures::executor::block_on(verify_hydra(Path::new("/usr/bin/hydra"), out));
        assert!(matches!(status, BackendStatus::Rejected { .. }));
        if let BackendStatus::Rejected { reason, .. } = status {
            assert!(reason.contains("THC"));
        }
    }

    #[test]
    fn accepts_aria2_version_output() {
        let out = "aria2 version 1.37.0\nCopyright (C) 2006, 2019 Tatsuhiro Tsujikawa";
        let status = verify_aria2(Path::new("/usr/bin/aria2c"), out);
        assert!(status.is_ready());
        assert_eq!(status.installed().unwrap().version, "aria2 version 1.37.0");
    }

    #[test]
    fn rejects_unknown_aria2_output() {
        let status = verify_aria2(Path::new("/bin/false"), "not aria2");
        assert!(matches!(status, BackendStatus::Rejected { .. }));
    }

    #[test]
    fn kinds_round_trip_ids() {
        assert_eq!(BackendKind::from_id("aria2c"), Some(BackendKind::Aria2c));
        assert_eq!(BackendKind::from_id("hydra"), Some(BackendKind::Hydra));
        assert_eq!(BackendKind::from_id("wget"), None);
    }
}
