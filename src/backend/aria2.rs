//! aria2c adapter: CLI plans plus the localhost JSON-RPC client.
//!
//! The manager starts one aria2c daemon per job on a random loopback port with a
//! fresh secret. The daemon listens on `127.0.0.1` only, is tied to the KIRIN
//! process with `--stop-with-process`, and is shut down when the job ends. That
//! gives real pause/resume and byte counters without exposing RPC to the network
//! or writing the secret anywhere.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Map, Value};

use crate::backend::traits::{
    BackendError, Capabilities, CommandPlan, DownloadBackend, StartSpec,
};
use crate::backend::BackendKind;

const RPC_TIMEOUT: Duration = Duration::from_secs(10);

/// aria2c.
#[derive(Debug, Default, Clone, Copy)]
pub struct Aria2Backend;

impl DownloadBackend for Aria2Backend {
    fn kind(&self) -> BackendKind {
        BackendKind::Aria2c
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            live_progress: true,
            true_pause: true,
            resume: true,
            speed_limit: true,
            checksum: true,
            retry_control: true,
            rpc: true,
        }
    }

    /// One-shot CLI invocation.
    ///
    /// The manager normally uses the RPC daemon below, because that provides
    /// pause and live status; this plan is the honest equivalent for scripted
    /// runs and is covered by tests.
    fn command(&self, spec: &StartSpec) -> Result<CommandPlan, BackendError> {
        let mut plan = CommandPlan::new(&spec.binary)
            .cwd(spec.directory.clone())
            .arg("--no-conf")
            .arg("--dir")
            .arg(spec.directory.display().to_string())
            .arg("--out")
            .arg(spec.filename.clone())
            .args(["--split", &spec.settings.connections.to_string()])
            .args([
                "--max-connection-per-server",
                &spec.settings.connections.to_string(),
            ])
            .args(["--min-split-size", "1M"])
            .arg(format!(
                "--continue={}",
                if spec.resume { "true" } else { "false" }
            ))
            .args(["--max-tries", &spec.settings.retries.to_string()])
            .args([
                "--retry-wait",
                &spec.settings.retry_delay_secs.to_string(),
            ])
            .arg("--auto-file-renaming=false")
            .args(["--file-allocation", "none"])
            .arg(format!(
                "--allow-overwrite={}",
                if spec.overwrite { "true" } else { "false" }
            ))
            .arg("--summary-interval=1");

        if let Some(limit) = spec.settings.speed_limit_bps.filter(|l| *l > 0) {
            plan = plan.args(["--max-download-limit", &limit.to_string()]);
        }
        if spec.settings.verify {
            if let Some(checksum) = spec.checksum.as_deref().and_then(aria2_checksum) {
                plan = plan.args(["--checksum", &checksum]);
            }
        }

        Ok(plan.arg(spec.url_str()))
    }
}

/// The daemon command for one job's private RPC channel.
pub fn daemon_plan(binary: &Path, port: u16, secret: &str) -> CommandPlan {
    CommandPlan::new(binary)
        .arg("--no-conf")
        .arg("--enable-rpc=true")
        .arg("--rpc-listen-all=false")
        .args(["--rpc-listen-port", &port.to_string()])
        .args(["--rpc-secret", secret])
        .arg("--rpc-allow-origin-all=false")
        .arg(format!(
            "--stop-with-process={}",
            std::process::id()
        ))
        .args(["--summary-interval", "0"])
        .args(["--console-log-level", "warn"])
        .args(["--file-allocation", "none"])
        .args(["--auto-save-interval", "0"])
        .arg("--quiet=true")
}

/// The per-download options passed to `aria2.addUri`.
pub fn download_options(spec: &StartSpec) -> Result<Map<String, Value>, BackendError> {
    let mut options = Map::new();
    let mut put = |key: &str, value: String| {
        options.insert(key.to_string(), Value::String(value));
    };

    put("dir", spec.directory.display().to_string());
    put("out", spec.filename.clone());
    put("split", spec.settings.connections.to_string());
    put(
        "max-connection-per-server",
        spec.settings.connections.to_string(),
    );
    put("min-split-size", "1M".to_string());
    put("continue", bool_string(spec.resume));
    put("max-tries", spec.settings.retries.to_string());
    put("retry-wait", spec.settings.retry_delay_secs.to_string());
    put("auto-file-renaming", bool_string(false));
    put("file-allocation", "none".to_string());
    put("allow-overwrite", bool_string(spec.overwrite));
    put("remote-time", bool_string(true));
    put("user-agent", format!("kirin/{}", env!("CARGO_PKG_VERSION")));

    if let Some(limit) = spec.settings.speed_limit_bps.filter(|l| *l > 0) {
        put("max-download-limit", limit.to_string());
    }
    if spec.settings.verify {
        if let Some(checksum) = spec.checksum.as_deref().and_then(aria2_checksum) {
            put("checksum", checksum);
        }
    }

    Ok(options)
}

fn bool_string(value: bool) -> String {
    if value { "true" } else { "false" }.to_string()
}

/// Convert `sha256:<hex>` (Hydra spelling) to `sha-256=<hex>` (aria2 spelling).
pub fn aria2_checksum(spec: &str) -> Option<String> {
    let (algo, hex) = spec.split_once(':')?;
    if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let algo = match algo.to_ascii_lowercase().replace('-', "").as_str() {
        "md5" => "md5",
        "sha1" => "sha-1",
        "sha256" => "sha-256",
        "sha512" => "sha-512",
        _ => return None,
    };
    Some(format!("{algo}={hex}"))
}

#[derive(Debug, Clone, Deserialize)]
pub struct Aria2Status {
    pub gid: String,
    pub status: String,
    #[serde(rename = "totalLength", default)]
    pub total_length: String,
    #[serde(rename = "completedLength", default)]
    pub completed_length: String,
    #[serde(rename = "downloadSpeed", default)]
    pub download_speed: String,
    #[serde(rename = "connections", default)]
    pub connections: String,
    #[serde(rename = "errorCode", default)]
    pub error_code: Option<String>,
    #[serde(rename = "errorMessage", default)]
    pub error_message: Option<String>,
    #[serde(rename = "files", default)]
    pub files: Vec<Aria2File>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Aria2File {
    #[serde(rename = "path", default)]
    pub path: String,
    #[serde(rename = "length", default)]
    pub length: String,
    #[serde(rename = "completedLength", default)]
    pub completed_length: String,
}

impl Aria2Status {
    pub fn downloaded(&self) -> u64 {
        parse_num(&self.completed_length)
    }

    pub fn total(&self) -> Option<u64> {
        let total = parse_num(&self.total_length);
        if total > 0 {
            Some(total)
        } else {
            None
        }
    }

    pub fn speed(&self) -> f64 {
        parse_num(&self.download_speed) as f64
    }

    pub fn connection_count(&self) -> u32 {
        parse_num(&self.connections) as u32
    }

    pub fn is_complete(&self) -> bool {
        self.status == "complete"
    }

    pub fn is_error(&self) -> bool {
        self.status == "error"
    }

    pub fn is_paused(&self) -> bool {
        self.status == "paused"
    }

    pub fn is_removed(&self) -> bool {
        self.status == "removed"
    }

    pub fn error_summary(&self) -> Option<String> {
        let code = self.error_code.as_deref()?.parse::<i64>().ok()?;
        if code == 0 {
            return None;
        }
        let message = self
            .error_message
            .as_deref()
            .filter(|m| !m.is_empty())
            .unwrap_or("unknown error");
        Some(format!(
            "{} (aria2 error {code})",
            aria2_error_message(code, message)
        ))
    }
}

fn parse_num(value: &str) -> u64 {
    value.parse::<u64>().unwrap_or(0)
}

/// aria2 exit/error codes, from the official manual.
pub fn aria2_error_message(code: i64, raw: &str) -> String {
    let friendly = match code {
        1 => "unknown error",
        2 => "transfer timed out",
        3 => "resource not found (HTTP 404)",
        4 => "too many resource-not-found responses",
        5 => "download aborted because the speed was too slow",
        6 => "network problem or DNS failure",
        7 => "unfinished download in progress",
        8 => "server does not support resume",
        9 => "not enough disk space",
        10 => "piece length differs from the control file",
        11 => "another download is using the same file",
        12 => "another download is using the same info hash",
        13 => "destination file already exists",
        14 => "resume failed; the control file and data do not match",
        15 => "cannot create or rename the file",
        16 => "cannot open the file (permission denied?)",
        17 => "file already exists on the filesystem",
        18 => "cannot create the directory",
        19 => "name resolution failed (DNS)",
        20 => "could not parse the Metalink document",
        21 => "FTP command failed",
        22 => "HTTP response header was invalid or the status was an error",
        23 => "too many redirects",
        24 => "HTTP authorization failed",
        25 => "could not parse the bencoded file",
        26 => "torrent file is corrupted or missing data",
        27 => "Magnet URI is invalid",
        28 => "bad or unrecognised option",
        29 => "remote server was unable to handle the request",
        30 => "could not parse the JSON-RPC request",
        32 => "checksum validation failed",
        _ => "download failed",
    };
    if raw.is_empty() || raw.eq_ignore_ascii_case("unknown") {
        friendly.to_string()
    } else {
        format!("{friendly} — {raw}")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error("aria2 RPC transport error: {0}")]
    Transport(String),
    #[error("aria2 RPC error {code}: {message}")]
    Remote { code: i64, message: String },
    #[error("unexpected aria2 RPC response: {0}")]
    Protocol(String),
}

/// Minimal JSON-RPC client for aria2.
#[derive(Clone)]
pub struct Aria2Rpc {
    client: reqwest::Client,
    endpoint: String,
    secret: String,
}

impl Aria2Rpc {
    pub fn new(port: u16, secret: &str) -> Self {
        let client = reqwest::Client::builder()
            .timeout(RPC_TIMEOUT)
            .no_proxy()
            .build()
            .unwrap_or_default();
        Self {
            client,
            endpoint: format!("http://127.0.0.1:{port}/jsonrpc"),
            secret: secret.to_string(),
        }
    }

    async fn call(&self, method: &str, mut params: Vec<Value>) -> Result<Value, RpcError> {
        params.insert(0, Value::String(format!("token:{}", self.secret)));
        let body = json!({
            "jsonrpc": "2.0",
            "id": "kirin",
            "method": method,
            "params": params,
        });
        let response = self
            .client
            .post(&self.endpoint)
            .json(&body)
            .send()
            .await
            .map_err(|e| RpcError::Transport(e.to_string()))?;
        let status = response.status();
        let text = response
            .text()
            .await
            .map_err(|e| RpcError::Transport(e.to_string()))?;
        if !status.is_success() {
            return Err(RpcError::Protocol(format!(
                "HTTP {} from aria2 RPC",
                status.as_u16()
            )));
        }
        let value: Value =
            serde_json::from_str(&text).map_err(|e| RpcError::Protocol(e.to_string()))?;
        if let Some(error) = value.get("error") {
            let code = error.get("code").and_then(Value::as_i64).unwrap_or(-1);
            let message = error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            return Err(RpcError::Remote { code, message });
        }
        value
            .get("result")
            .cloned()
            .ok_or_else(|| RpcError::Protocol("response has no result".into()))
    }

    /// Wait until the daemon answers `aria2.getVersion`.
    pub async fn wait_ready(&self, timeout: Duration) -> Result<String, RpcError> {
        let deadline = tokio::time::Instant::now() + timeout;
        let mut last = RpcError::Transport("aria2 did not start".into());
        loop {
            match self.get_version().await {
                Ok(version) => return Ok(version),
                Err(err) => last = err,
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(last);
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
    }

    pub async fn get_version(&self) -> Result<String, RpcError> {
        let result = self.call("aria2.getVersion", vec![]).await?;
        Ok(result
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string())
    }

    pub async fn add_uri(
        &self,
        options: &Map<String, Value>,
        url: &str,
    ) -> Result<String, RpcError> {
        let result = self
            .call(
                "aria2.addUri",
                vec![json!([url]), Value::Object(options.clone())],
            )
            .await?;
        result
            .as_str()
            .map(|s| s.to_string())
            .ok_or_else(|| RpcError::Protocol("addUri did not return a gid".into()))
    }

    pub async fn tell_status(&self, gid: &str) -> Result<Aria2Status, RpcError> {
        let keys = [
            "gid",
            "status",
            "totalLength",
            "completedLength",
            "downloadSpeed",
            "connections",
            "errorCode",
            "errorMessage",
            "files",
        ];
        let result = self
            .call("aria2.tellStatus", vec![json!(gid), json!(keys)])
            .await?;
        serde_json::from_value(result).map_err(|e| RpcError::Protocol(e.to_string()))
    }

    pub async fn get_global_stat(&self) -> Result<BTreeMap<String, String>, RpcError> {
        let result = self.call("aria2.getGlobalStat", vec![]).await?;
        Ok(serde_json::from_value(result).unwrap_or_default())
    }

    pub async fn pause(&self, gid: &str) -> Result<(), RpcError> {
        self.call("aria2.pause", vec![json!(gid)]).await.map(|_| ())
    }

    pub async fn unpause(&self, gid: &str) -> Result<(), RpcError> {
        self.call("aria2.unpause", vec![json!(gid)])
            .await
            .map(|_| ())
    }

    pub async fn remove(&self, gid: &str) -> Result<(), RpcError> {
        self.call("aria2.remove", vec![json!(gid)]).await.map(|_| ())
    }

    pub async fn shutdown(&self) -> Result<(), RpcError> {
        self.call("aria2.shutdown", vec![]).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::presets::EffectiveSettings;

    fn spec() -> StartSpec {
        StartSpec {
            binary: "aria2c".into(),
            url: url::Url::parse("https://example.com/big.iso").unwrap(),
            directory: "/tmp".into(),
            filename: "big.iso".into(),
            settings: EffectiveSettings {
                connections: 8,
                retries: 5,
                retry_delay_secs: 3,
                speed_limit_bps: Some(1_000_000),
                resume: true,
                verify: true,
                parallel_jobs: 2,
                notes: vec![],
            },
            checksum: Some("sha256:abcdef".into()),
            resume: true,
            overwrite: false,
        }
    }

    #[test]
    fn maps_checksum_spelling() {
        assert_eq!(
            aria2_checksum("sha256:abcdef").as_deref(),
            Some("sha-256=abcdef")
        );
        assert_eq!(aria2_checksum("sha1:abcd").as_deref(), Some("sha-1=abcd"));
        assert_eq!(aria2_checksum("crc32:abcd"), None);
        assert_eq!(aria2_checksum("sha256:zz"), None);
    }

    #[test]
    fn rpc_options_use_aria2_names() {
        let options = download_options(&spec()).unwrap();
        assert_eq!(options.get("dir").unwrap(), "/tmp");
        assert_eq!(options.get("out").unwrap(), "big.iso");
        assert_eq!(options.get("split").unwrap(), "8");
        assert_eq!(options.get("continue").unwrap(), "true");
        assert_eq!(options.get("max-tries").unwrap(), "5");
        assert_eq!(options.get("checksum").unwrap(), "sha-256=abcdef");
        // Never leak Hydra flags into aria2.
        assert!(!options.contains_key("--limit-rate"));
    }

    #[test]
    fn daemon_is_loopback_only() {
        let plan = daemon_plan(Path::new("/usr/bin/aria2c"), 6811, "s3cret");
        let joined = plan.args.join(" ");
        assert!(joined.contains("--rpc-listen-all=false"));
        assert!(joined.contains("--rpc-listen-port 6811"));
        assert!(joined.contains("--rpc-secret s3cret"));
        assert!(joined.contains("--stop-with-process="));
        assert!(joined.contains("--enable-rpc=true"));
        assert!(joined.contains("--quiet=true"));
    }

    #[test]
    fn parses_status_payload() {
        let raw = r#"{
            "gid": "2089b05ecca3d829",
            "status": "active",
            "totalLength": "5242880000",
            "completedLength": "2620000000",
            "downloadSpeed": "48600000",
            "connections": "8",
            "files": [{"path": "/tmp/big.iso", "length": "5242880000", "completedLength": "2620000000"}]
        }"#;
        let status: Aria2Status = serde_json::from_str(raw).unwrap();
        assert_eq!(status.downloaded(), 2_620_000_000);
        assert_eq!(status.total(), Some(5_242_880_000));
        assert_eq!(status.connection_count(), 8);
        assert!((status.speed() - 48_600_000.0).abs() < 1.0);
        assert!(status.error_summary().is_none());
    }

    #[test]
    fn maps_common_aria2_errors() {
        assert!(aria2_error_message(3, "").contains("404"));
        assert!(aria2_error_message(9, "").contains("disk space"));
        assert!(aria2_error_message(24, "Unauthorized").contains("Unauthorized"));
        assert!(aria2_error_message(0, "boom").contains("boom"));
    }

    #[test]
    fn one_shot_command_has_no_rpc_flags() {
        let plan = Aria2Backend.command(&spec()).unwrap();
        let joined = plan.args.join(" ");
        assert!(joined.contains("--split 8"));
        assert!(joined.contains("--max-connection-per-server 8"));
        assert!(joined.contains("--continue=true"));
        assert!(joined.contains("--allow-overwrite=false"));
        assert!(joined.contains("--checksum sha-256=abcdef"));
        assert!(!joined.contains("--enable-rpc"));
        assert!(joined.ends_with("https://example.com/big.iso"));
    }
}
