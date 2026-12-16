//! Engine adapters: real command lines, not placeholders.

use std::path::PathBuf;

use kirin::backend::aria2::{aria2_checksum, daemon_plan, download_options};
use kirin::backend::traits::StartSpec;
use kirin::backend::{plan_for, BackendKind, LaunchPlan};
use kirin::config::DownloadConfig;
use kirin::download::presets::{CustomSettings, EffectiveSettings, PresetKind};
use url::Url;

fn settings() -> EffectiveSettings {
    let mut config = DownloadConfig::default();
    config.max_connections = 16;
    let custom = CustomSettings {
        connections: 6,
        retries: 4,
        retry_delay_secs: 3,
        speed_limit_kib: Some(512),
        resume: true,
        verify: true,
        parallel_jobs: 3,
    };
    EffectiveSettings::resolve(PresetKind::Custom, &custom, None, &config)
}

fn spec() -> StartSpec {
    StartSpec {
        binary: PathBuf::from("/usr/bin/engine"),
        url: Url::parse("https://example.com/archive.iso").unwrap(),
        directory: PathBuf::from("/tmp/downloads"),
        filename: "archive.iso".into(),
        settings: settings(),
        checksum: Some("sha256:0123abcd".into()),
        resume: true,
        overwrite: false,
    }
}

#[test]
fn hydra_plan_uses_only_hydra_flags() {
    let plan = match plan_for(BackendKind::Hydra, &spec()).unwrap() {
        LaunchPlan::Process(plan) => plan,
        _ => panic!("Hydra must be a process plan"),
    };
    let args = plan.args.join(" ");
    assert_eq!(plan.program, PathBuf::from("/usr/bin/engine"));
    assert!(args.contains("-P /tmp/downloads"));
    assert!(args.contains("-O archive.iso"));
    assert!(args.contains("-x 6"));
    assert!(args.contains("-c"));
    assert!(args.contains("--limit-rate 524288"));
    assert!(args.contains("--checksum sha256:0123abcd"));
    assert!(args.ends_with("https://example.com/archive.iso"));
    // No aria2 option may leak into the Hydra invocation.
    for forbidden in ["--split", "--max-connection-per-server", "--enable-rpc", "--dir"] {
        assert!(!args.contains(forbidden), "{forbidden} leaked into Hydra args");
    }
}

#[test]
fn aria2_plan_is_a_private_rpc_daemon() {
    let (daemon, port, secret, options) = match plan_for(BackendKind::Aria2c, &spec()).unwrap() {
        LaunchPlan::Aria2Rpc {
            daemon,
            port,
            secret,
            options,
        } => (daemon, port, secret, options),
        _ => panic!("aria2 must be an RPC plan"),
    };
    let args = daemon.args.join(" ");
    assert!(args.contains("--enable-rpc=true"));
    assert!(args.contains("--rpc-listen-all=false"));
    assert!(args.contains(&format!("--rpc-listen-port {port}")));
    assert!(args.contains(&format!("--rpc-secret {secret}")));
    assert!(args.contains("--stop-with-process="));
    assert_ne!(port, 0);

    assert_eq!(options.get("split").unwrap(), "6");
    assert_eq!(options.get("max-connection-per-server").unwrap(), "6");
    assert_eq!(options.get("max-download-limit").unwrap(), "524288");
    assert_eq!(options.get("checksum").unwrap(), "sha-256=0123abcd");
    assert_eq!(options.get("continue").unwrap(), "true");
}

#[test]
fn convert_checksums_to_aria2_spelling() {
    assert_eq!(
        aria2_checksum("sha256:ABC123").as_deref(),
        Some("sha-256=ABC123")
    );
    assert_eq!(aria2_checksum("sha1:abc").as_deref(), Some("sha-1=abc"));
    assert_eq!(aria2_checksum("md5:abc").as_deref(), Some("md5=abc"));
    assert_eq!(aria2_checksum("sha512:abc").as_deref(), Some("sha-512=abc"));
    assert!(aria2_checksum("crc32:abc").is_none());
    assert!(aria2_checksum("sha256:").is_none());
    assert!(aria2_checksum("not-a-checksum").is_none());
}

#[test]
fn daemon_never_listens_publicly() {
    let plan = daemon_plan(&PathBuf::from("aria2c"), 6811, "s3cret");
    let args = plan.args.join(" ");
    assert!(args.contains("--rpc-listen-all=false"));
    assert!(!args.contains("--rpc-listen-all=true"));
    assert!(args.contains("--rpc-secret s3cret"));
}

#[test]
fn aria2_download_options_are_strings() {
    let options = download_options(&spec()).unwrap();
    for (key, value) in &options {
        assert!(value.is_string(), "option {key} must be a JSON string");
    }
    assert_eq!(options.get("dir").unwrap(), "/tmp/downloads");
    assert_eq!(options.get("out").unwrap(), "archive.iso");
    assert_eq!(options.get("retry-wait").unwrap(), "3");
}

#[tokio::test]
async fn detection_handles_a_missing_binary() {
    let status = kirin::backend::detect(
        BackendKind::Aria2c,
        Some(std::path::Path::new("/nonexistent/kirin/aria2c")),
    )
    .await;
    assert!(!status.is_ready());
    assert!(status.installed().is_none());
    assert!(!status.hint().is_empty());
}
