//! Persistent configuration (`~/.config/kirin/config.toml`).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::backend::BackendKind;
use crate::download::presets::{CustomSettings, PresetKind};
use crate::utils::filesystem;

/// The whole configuration file.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Backend used for new downloads.
    pub backend: BackendKind,
    /// Preset selected for new downloads.
    pub default_preset: PresetKind,
    /// Where downloads are saved.
    pub download_directory: PathBuf,
    /// `github-dark` is the only shipped theme, but the key is stable.
    pub theme: String,
    /// How many finished jobs to keep in the history file.
    pub history_limit: usize,
    pub ui: UiConfig,
    pub download: DownloadConfig,
    pub presets: PresetConfig,
    pub backends: BackendPaths,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiConfig {
    pub show_speed_graph: bool,
    pub refresh_rate_ms: u64,
    pub max_log_lines: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct DownloadConfig {
    pub max_connections: u8,
    pub retry_attempts: u32,
    pub resume: bool,
    /// How many jobs may run at the same time across both engines.
    pub max_concurrent: usize,
    /// Refuse to start a job when the filesystem has less free space than the
    /// file needs, plus this safety margin in MiB.
    pub disk_space_margin_mib: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetConfig {
    pub custom: CustomSettings,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BackendPaths {
    /// Optional explicit path to the engine binary. `None` means `$PATH`.
    pub aria2c: Option<PathBuf>,
    pub hydra: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            backend: BackendKind::Aria2c,
            default_preset: PresetKind::Smart,
            download_directory: filesystem::default_download_dir(),
            theme: "github-dark".to_string(),
            history_limit: 200,
            ui: UiConfig::default(),
            download: DownloadConfig::default(),
            presets: PresetConfig::default(),
            backends: BackendPaths::default(),
        }
    }
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            show_speed_graph: true,
            refresh_rate_ms: 250,
            max_log_lines: 2000,
        }
    }
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            max_connections: 8,
            retry_attempts: 5,
            resume: true,
            max_concurrent: 3,
            disk_space_margin_mib: 64,
        }
    }
}

impl Config {
    /// The default configuration path.
    pub fn path() -> PathBuf {
        filesystem::config_dir().join("config.toml")
    }

    /// Load the configuration, falling back to defaults (and logging why).
    pub fn load() -> Self {
        Self::load_from(&Self::path())
    }

    pub fn load_from(path: &Path) -> Self {
        match std::fs::read_to_string(path) {
            Ok(text) => match toml::from_str::<Config>(&text) {
                Ok(mut config) => {
                    config.normalize();
                    config
                }
                Err(err) => {
                    tracing::warn!(path = %path.display(), %err, "invalid config, using defaults");
                    let mut config = Config::default();
                    config.normalize();
                    config
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "cannot read config, using defaults");
                Config::default()
            }
        }
    }

    /// Save to the default path, creating parent directories.
    pub fn save(&self) -> anyhow::Result<()> {
        self.save_to(&Self::path())
    }

    pub fn save_to(&self, path: &Path) -> anyhow::Result<()> {
        let text = toml::to_string_pretty(self)?;
        filesystem::write_atomic(path, text.as_bytes())?;
        Ok(())
    }

    /// Clamp values that would break the engine or the UI.
    pub fn normalize(&mut self) {
        self.download.max_connections = self.download.max_connections.clamp(1, 16);
        self.download.max_concurrent = self.download.max_concurrent.clamp(1, 16);
        self.download.retry_attempts = self.download.retry_attempts.min(50);
        self.ui.refresh_rate_ms = self.ui.refresh_rate_ms.clamp(50, 5_000);
        self.ui.max_log_lines = self.ui.max_log_lines.clamp(100, 20_000);
        self.history_limit = self.history_limit.clamp(10, 5_000);
        self.presets.custom.sanitize();
        if self.download_directory.as_os_str().is_empty() {
            self.download_directory = filesystem::default_download_dir();
        }
        if self.theme != "github-dark" {
            self.theme = "github-dark".to_string();
        }
    }

    /// The new-download directory with `~` already expanded.
    pub fn resolved_directory(&self) -> PathBuf {
        filesystem::expand_tilde(&self.download_directory)
    }

    /// Path configured for a backend, if any.
    pub fn backend_path(&self, kind: BackendKind) -> Option<&Path> {
        match kind {
            BackendKind::Aria2c => self.backends.aria2c.as_deref(),
            BackendKind::Hydra => self.backends.hydra.as_deref(),
        }
    }

    /// Record an explicit backend path (used by `--aria2c`/`--hydra` style setup
    /// through the detection flow).
    pub fn set_backend_path(&mut self, kind: BackendKind, path: Option<PathBuf>) {
        match kind {
            BackendKind::Aria2c => self.backends.aria2c = path,
            BackendKind::Hydra => self.backends.hydra = path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_sane() {
        let config = Config::default();
        assert_eq!(config.backend, BackendKind::Aria2c);
        assert_eq!(config.default_preset, PresetKind::Smart);
        assert!(config.download.max_concurrent >= 1);
    }

    #[test]
    fn round_trips_through_toml() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let mut config = Config::default();
        config.backend = BackendKind::Hydra;
        config.default_preset = PresetKind::Turbo;
        config.download.max_concurrent = 7;
        config.save_to(&path).unwrap();

        let loaded = Config::load_from(&path);
        assert_eq!(loaded.backend, BackendKind::Hydra);
        assert_eq!(loaded.default_preset, PresetKind::Turbo);
        assert_eq!(loaded.download.max_concurrent, 7);
    }

    #[test]
    fn invalid_values_are_clamped() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        std::fs::write(
            &path,
            "[download]\nmax_connections = 99\nmax_concurrent = 0\n[ui]\nrefresh_rate_ms = 1\n",
        )
        .unwrap();
        let config = Config::load_from(&path);
        assert_eq!(config.download.max_connections, 16);
        assert_eq!(config.download.max_concurrent, 1);
        assert_eq!(config.ui.refresh_rate_ms, 50);
    }
}
