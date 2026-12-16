//! The six download profiles and their mapping to engine settings.

use serde::{Deserialize, Serialize};

use crate::config::DownloadConfig;
use crate::download::metadata::RemoteMetadata;

/// A download profile shown in the dashboard preset selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum PresetKind {
    #[default]
    Smart,
    Turbo,
    LargeFile,
    Gentle,
    Compatibility,
    Custom,
}

impl PresetKind {
    pub const ALL: [PresetKind; 6] = [
        PresetKind::Smart,
        PresetKind::Turbo,
        PresetKind::LargeFile,
        PresetKind::Gentle,
        PresetKind::Compatibility,
        PresetKind::Custom,
    ];

    /// Stable id used in config and history.
    pub fn id(self) -> &'static str {
        match self {
            PresetKind::Smart => "smart",
            PresetKind::Turbo => "turbo",
            PresetKind::LargeFile => "large_file",
            PresetKind::Gentle => "gentle",
            PresetKind::Compatibility => "compatibility",
            PresetKind::Custom => "custom",
        }
    }

    /// Uppercase label for the dashboard.
    pub fn label(self) -> &'static str {
        match self {
            PresetKind::Smart => "SMART",
            PresetKind::Turbo => "TURBO",
            PresetKind::LargeFile => "LARGE FILE",
            PresetKind::Gentle => "GENTLE",
            PresetKind::Compatibility => "COMPATIBILITY",
            PresetKind::Custom => "CUSTOM",
        }
    }

    /// One-line explanation for the preset picker.
    pub fn description(self) -> &'static str {
        match self {
            PresetKind::Smart => "Adaptive everyday profile — recommended",
            PresetKind::Turbo => "Maximum practical throughput with backoff",
            PresetKind::LargeFile => "ISOs and archives, integrity check on",
            PresetKind::Gentle => "Low load, few connections",
            PresetKind::Compatibility => "Single connection for restrictive servers",
            PresetKind::Custom => "Your own connections, retries and limits",
        }
    }

    /// Shorten to fit narrow panels.
    pub fn short(self) -> &'static str {
        match self {
            PresetKind::Smart => "SMART",
            PresetKind::Turbo => "TURBO",
            PresetKind::LargeFile => "LARGE",
            PresetKind::Gentle => "GENTLE",
            PresetKind::Compatibility => "COMPAT",
            PresetKind::Custom => "CUSTOM",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    /// Next preset, wrapping around (used by the `P` key).
    pub fn next(self) -> Self {
        let index = Self::ALL.iter().position(|p| *p == self).unwrap_or(0);
        Self::ALL[(index + 1) % Self::ALL.len()]
    }

    pub fn index(self) -> usize {
        Self::ALL.iter().position(|p| *p == self).unwrap_or(0)
    }
}

/// User-configured values for the CUSTOM profile.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomSettings {
    pub connections: u8,
    pub retries: u32,
    pub retry_delay_secs: u64,
    /// `None` or 0 means unlimited.
    pub speed_limit_kib: Option<u32>,
    pub resume: bool,
    pub verify: bool,
    pub parallel_jobs: u8,
}

impl Default for CustomSettings {
    fn default() -> Self {
        Self {
            connections: 4,
            retries: 5,
            retry_delay_secs: 3,
            speed_limit_kib: None,
            resume: true,
            verify: false,
            parallel_jobs: 2,
        }
    }
}

impl CustomSettings {
    pub fn sanitize(&mut self) {
        self.connections = self.connections.clamp(1, 16);
        self.retries = self.retries.min(50);
        self.retry_delay_secs = self.retry_delay_secs.min(300);
        self.parallel_jobs = self.parallel_jobs.clamp(1, 16);
        if self.speed_limit_kib == Some(0) {
            self.speed_limit_kib = None;
        }
    }

    /// Speed limit in bytes per second.
    pub fn speed_limit_bps(&self) -> Option<u64> {
        self.speed_limit_kib
            .filter(|k| *k > 0)
            .map(|k| k as u64 * 1024)
    }
}

/// Concrete settings handed to a backend for one job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EffectiveSettings {
    pub connections: u8,
    pub retries: u32,
    pub retry_delay_secs: u64,
    pub speed_limit_bps: Option<u64>,
    pub resume: bool,
    pub verify: bool,
    pub parallel_jobs: u8,
    /// Why the profile reduced a value, shown in the details panel.
    pub notes: Vec<String>,
}

impl EffectiveSettings {
    /// Compute the profile for a specific download.
    ///
    /// SMART narrows concurrency to what the server and file size can actually
    /// use; TURBO and LARGE FILE also drop to one connection when the origin does
    /// not advertise byte-range support, because splitting is impossible there.
    pub fn resolve(
        kind: PresetKind,
        custom: &CustomSettings,
        meta: Option<&RemoteMetadata>,
        config: &DownloadConfig,
    ) -> Self {
        let ranges = meta.and_then(|m| m.accept_ranges);
        let total = meta.and_then(|m| m.total);
        let mut notes = Vec::new();

        let (mut connections, retries, retry_delay_secs, verify) = match kind {
            PresetKind::Smart => (6u8, 5u32, 3u64, false),
            PresetKind::Turbo => (16, 8, 2, false),
            PresetKind::LargeFile => (12, 10, 4, true),
            PresetKind::Gentle => (2, 3, 5, false),
            PresetKind::Compatibility => (1, 5, 6, false),
            PresetKind::Custom => (
                custom.connections,
                custom.retries,
                custom.retry_delay_secs,
                custom.verify,
            ),
        };

        match kind {
            PresetKind::Smart => {
                if ranges == Some(false) {
                    connections = 1;
                    notes.push("server does not support ranges; using one connection".into());
                } else if let Some(size) = total {
                    if size < 4_000_000 {
                        connections = 1;
                    } else if size < 32_000_000 {
                        connections = 4;
                    }
                }
            }
            PresetKind::Turbo | PresetKind::LargeFile => {
                if ranges == Some(false) {
                    connections = 1;
                    notes.push("server does not support ranges; using one connection".into());
                }
            }
            PresetKind::Gentle | PresetKind::Compatibility => {}
            PresetKind::Custom => {}
        }

        let speed_limit_bps = match kind {
            PresetKind::Custom => custom.speed_limit_bps(),
            _ => None,
        };

        let resume = match kind {
            PresetKind::Custom => custom.resume,
            _ => config.resume,
        };

        let parallel_jobs = match kind {
            PresetKind::Custom => custom.parallel_jobs,
            _ => config.max_concurrent.min(16) as u8,
        };

        // The global connection ceiling from the config caps every profile.
        let ceiling = config.max_connections.clamp(1, 16);
        if connections > ceiling {
            connections = ceiling;
            notes.push(format!("capped at {ceiling} connections by config"));
        }

        Self {
            connections: connections.clamp(1, 16),
            retries,
            retry_delay_secs,
            speed_limit_bps,
            resume,
            verify,
            parallel_jobs,
            notes,
        }
    }

    /// Human summary for the details panel.
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{} conn", self.connections)];
        if self.speed_limit_bps.is_some() {
            parts.push("rate-limited".to_string());
        }
        if self.verify {
            parts.push("verify".to_string());
        }
        parts.join(" · ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta(size: u64, ranges: bool) -> RemoteMetadata {
        RemoteMetadata {
            total: Some(size),
            accept_ranges: Some(ranges),
            ..RemoteMetadata::default()
        }
    }

    #[test]
    fn preset_cycle_covers_all_profiles() {
        let mut preset = PresetKind::Smart;
        for _ in 0..PresetKind::ALL.len() {
            preset = preset.next();
        }
        assert_eq!(preset, PresetKind::Smart);
    }

    #[test]
    fn ids_round_trip() {
        for preset in PresetKind::ALL {
            assert_eq!(PresetKind::from_id(preset.id()), Some(preset));
        }
    }

    #[test]
    fn compatibility_uses_one_connection() {
        let config = DownloadConfig::default();
        let settings = EffectiveSettings::resolve(
            PresetKind::Compatibility,
            &CustomSettings::default(),
            Some(&meta(1_000_000_000, true)),
            &config,
        );
        assert_eq!(settings.connections, 1);
    }

    #[test]
    fn smart_adapts_to_size_and_ranges() {
        let config = DownloadConfig::default();
        let small = EffectiveSettings::resolve(
            PresetKind::Smart,
            &CustomSettings::default(),
            Some(&meta(1_000_000, true)),
            &config,
        );
        assert_eq!(small.connections, 1);

        let no_ranges = EffectiveSettings::resolve(
            PresetKind::Smart,
            &CustomSettings::default(),
            Some(&meta(900_000_000, false)),
            &config,
        );
        assert_eq!(no_ranges.connections, 1);
        assert!(!no_ranges.notes.is_empty());

        let big = EffectiveSettings::resolve(
            PresetKind::Smart,
            &CustomSettings::default(),
            Some(&meta(900_000_000, true)),
            &config,
        );
        assert_eq!(big.connections, 6);
    }

    #[test]
    fn config_ceiling_caps_turbo() {
        let mut config = DownloadConfig::default();
        config.max_connections = 4;
        let settings = EffectiveSettings::resolve(
            PresetKind::Turbo,
            &CustomSettings::default(),
            Some(&meta(900_000_000, true)),
            &config,
        );
        assert_eq!(settings.connections, 4);
        assert!(settings.notes.iter().any(|n| n.contains("capped")));
    }

    #[test]
    fn custom_profile_is_used_verbatim() {
        let mut config = DownloadConfig::default();
        config.max_connections = 16;
        let custom = CustomSettings {
            connections: 12,
            retries: 2,
            speed_limit_kib: Some(512),
            verify: true,
            ..CustomSettings::default()
        };
        let settings = EffectiveSettings::resolve(PresetKind::Custom, &custom, None, &config);
        assert_eq!(settings.connections, 12);
        assert_eq!(settings.retries, 2);
        assert_eq!(settings.speed_limit_bps, Some(512 * 1024));
        assert!(settings.verify);
    }
}
