//! Preset resolution against real metadata shapes.

use kirin::config::DownloadConfig;
use kirin::download::metadata::RemoteMetadata;
use kirin::download::presets::{CustomSettings, EffectiveSettings, PresetKind};

fn meta(total: u64, ranges: bool) -> RemoteMetadata {
    RemoteMetadata {
        total: Some(total),
        accept_ranges: Some(ranges),
        ..RemoteMetadata::default()
    }
}

fn config() -> DownloadConfig {
    DownloadConfig::default()
}

#[test]
fn every_preset_produces_usable_settings() {
    let cfg = config();
    for preset in PresetKind::ALL {
        let settings =
            EffectiveSettings::resolve(preset, &CustomSettings::default(), None, &cfg);
        assert!(
            (1..=16).contains(&settings.connections),
            "{} gave {} connections",
            preset.id(),
            settings.connections
        );
        assert!(settings.parallel_jobs >= 1);
        assert!(!settings.notes.iter().any(|n| n.is_empty()));
    }
}

#[test]
fn smart_adapts_to_file_size() {
    let cfg = config();
    let tiny = EffectiveSettings::resolve(
        PresetKind::Smart,
        &CustomSettings::default(),
        Some(&meta(1_000_000, true)),
        &cfg,
    );
    let medium = EffectiveSettings::resolve(
        PresetKind::Smart,
        &CustomSettings::default(),
        Some(&meta(10_000_000, true)),
        &cfg,
    );
    let large = EffectiveSettings::resolve(
        PresetKind::Smart,
        &CustomSettings::default(),
        Some(&meta(200_000_000, true)),
        &cfg,
    );
    assert_eq!(tiny.connections, 1);
    assert_eq!(medium.connections, 4);
    assert!(large.connections >= medium.connections);
}

#[test]
fn no_range_support_drops_to_one_connection() {
    let cfg = config();
    for preset in [PresetKind::Turbo, PresetKind::LargeFile] {
        let settings = EffectiveSettings::resolve(
            preset,
            &CustomSettings::default(),
            Some(&meta(50_000_000, false)),
            &cfg,
        );
        assert_eq!(settings.connections, 1);
        assert!(settings.notes.iter().any(|n| n.contains("ranges")));
    }
}

#[test]
fn configuration_ceiling_wins() {
    let mut cfg = config();
    cfg.max_connections = 3;
    let settings = EffectiveSettings::resolve(
        PresetKind::Turbo,
        &CustomSettings::default(),
        Some(&meta(500_000_000, true)),
        &cfg,
    );
    assert_eq!(settings.connections, 3);
    assert!(settings.notes.iter().any(|n| n.contains("capped")));
}

#[test]
fn custom_carries_speed_limit_and_verification() {
    let mut cfg = config();
    cfg.max_connections = 16;
    let custom = CustomSettings {
        connections: 9,
        retries: 7,
        retry_delay_secs: 11,
        speed_limit_kib: Some(1024),
        resume: false,
        verify: true,
        parallel_jobs: 4,
    };
    let settings = EffectiveSettings::resolve(PresetKind::Custom, &custom, None, &cfg);
    assert_eq!(settings.connections, 9);
    assert_eq!(settings.retries, 7);
    assert_eq!(settings.retry_delay_secs, 11);
    assert_eq!(settings.speed_limit_bps, Some(1024 * 1024));
    assert!(!settings.resume);
    assert!(settings.verify);
    assert_eq!(settings.parallel_jobs, 4);
}

#[test]
fn preset_ids_round_trip_and_labels_are_unique() {
    let mut seen = std::collections::HashSet::new();
    for preset in PresetKind::ALL {
        assert_eq!(PresetKind::from_id(preset.id()), Some(preset));
        assert!(seen.insert(preset.label()));
    }
}
