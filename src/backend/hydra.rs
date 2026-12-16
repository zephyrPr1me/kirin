//! Hydra Download Manager adapter.
//!
//! Hydra's CLI (`hydra` / `hya`) has no RPC channel, so KIRIN runs it as a child
//! process and parses the plain progress lines it emits when stdout is not a
//! terminal:
//!
//! ```text
//! ubuntu.iso 52.4% 2.62 GB 48.60 MB/s reqs=12 repairs=0
//! ```
//!
//! Pause stops the process; resume restarts it with `-c`, which is Hydra's
//! documented continue flag. Nothing here invents capabilities Hydra lacks.

use std::path::Path;

use crate::backend::traits::{
    BackendError, Capabilities, CommandPlan, DownloadBackend, ProgressSample, StartSpec,
};
use crate::backend::BackendKind;
use crate::utils::format;

/// Hydra Download Manager.
#[derive(Debug, Default, Clone, Copy)]
pub struct HydraBackend;

impl DownloadBackend for HydraBackend {
    fn kind(&self) -> BackendKind {
        BackendKind::Hydra
    }

    fn capabilities(&self) -> Capabilities {
        Capabilities {
            live_progress: true,
            true_pause: false,
            resume: true,
            speed_limit: true,
            checksum: true,
            retry_control: false,
            rpc: false,
        }
    }

    fn command(&self, spec: &StartSpec) -> Result<CommandPlan, BackendError> {
        build_command(&spec.binary, spec)
    }
}

fn build_command(binary: &Path, spec: &StartSpec) -> Result<CommandPlan, BackendError> {
    if spec.filename.trim().is_empty() {
        return Err(BackendError::InvalidSettings {
            kind: BackendKind::Hydra,
            reason: "filename is empty".into(),
        });
    }

    let mut plan = CommandPlan::new(binary)
        .cwd(spec.directory.clone())
        .arg("-P")
        .arg(spec.directory.display().to_string())
        .arg("-O")
        .arg(spec.filename.clone())
        .arg("-x")
        .arg(spec.settings.connections.to_string())
        .arg("--timeout")
        .arg("30")
        .arg("--connect-timeout")
        .arg("15");

    if spec.resume {
        plan = plan.arg("-c");
    }
    if spec.overwrite {
        plan = plan.arg("-f");
    }
    if let Some(limit) = spec.settings.speed_limit_bps {
        if limit > 0 {
            plan = plan.arg("--limit-rate").arg(limit.to_string());
        }
    }
    if spec.settings.verify {
        if let Some(checksum) = spec.checksum.as_deref().filter(|c| !c.is_empty()) {
            plan = plan.arg("--checksum").arg(checksum.to_string());
        }
    }

    Ok(plan.arg(spec.url_str()))
}

/// Parse a Hydra progress line.
///
/// The format is stable across the non-TTY path: `<name> <pct> <bytes> <rate>/s
/// reqs=<n> repairs=<n>`. Names may contain spaces, so the fields are located
/// from the right by the percentage token.
pub fn parse_progress_line(line: &str) -> Option<ProgressSample> {
    let cleaned = strip_ansi(line);
    let tokens: Vec<&str> = cleaned.split_whitespace().collect();
    if tokens.len() < 7 {
        return None;
    }
    let pct_index = tokens
        .iter()
        .rposition(|t| t.ends_with('%') && t[..t.len() - 1].parse::<f64>().is_ok())?;
    let percent: f64 = tokens[pct_index][..tokens[pct_index].len() - 1]
        .parse()
        .ok()?;

    // `<value> <unit>` follows the percentage.
    let value: f64 = tokens.get(pct_index + 1)?.parse().ok()?;
    let unit = *tokens.get(pct_index + 2)?;
    let downloaded = size_from(value, unit)?;

    let speed = tokens
        .get(pct_index + 3)
        .zip(tokens.get(pct_index + 4))
        .filter(|(_, rate_unit)| rate_unit.contains('/'))
        .and_then(|(value, unit)| value.parse::<f64>().ok().map(|v| (v, unit)))
        .and_then(|(value, unit)| {
            let unit = unit.trim_end_matches("/s");
            size_from(value, unit).map(|n| n as f64)
        });

    let total = if percent > 0.01 {
        Some(((downloaded as f64 / percent) * 100.0).round() as u64)
    } else {
        None
    };

    Some(ProgressSample {
        downloaded,
        total,
        speed,
        connections: None,
    })
}

fn size_from(value: f64, unit: &str) -> Option<u64> {
    let multiplier = match unit.trim().to_ascii_lowercase().as_str() {
        "b" => 1.0,
        "k" | "kb" | "kib" => 1_000.0,
        "m" | "mb" | "mib" => 1_000_000.0,
        "g" | "gb" | "gib" => 1_000_000_000.0,
        "t" | "tb" | "tib" => 1_000_000_000_000.0,
        _ => return None,
    };
    Some((value * multiplier).round() as u64)
}

/// Remove ANSI escape sequences from a line.
pub fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            // CSI: ESC [ params final-byte; also skip OSC payloads.
            if chars.peek() == Some(&'[') {
                chars.next();
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                chars.next();
                for c in chars.by_ref() {
                    if c == '\x07' {
                        break;
                    }
                }
            }
            continue;
        }
        out.push(ch);
    }
    out
}

impl HydraBackend {
    /// Lines worth showing in the job log: failures and completion markers.
    pub fn is_meaningful_line(line: &str) -> bool {
        let lower = line.to_ascii_lowercase();
        lower.contains("error")
            || lower.contains("failed")
            || lower.contains("denied")
            || lower.contains("refused")
            || lower.contains("not found")
            || lower.contains("timed out")
            || lower.contains("checksum")
            || lower.contains("done")
            || lower.contains("saved")
    }
}

/// A short label for a Hydra exit status.
pub fn exit_label(code: Option<i32>) -> String {
    match code {
        Some(0) => "finished".to_string(),
        Some(code) => format!("exit code {code}"),
        None => "terminated by signal".to_string(),
    }
}

/// Render the tooltip for a speed sample parsed from Hydra.
pub fn sample_label(sample: &ProgressSample) -> String {
    format!(
        "{} at {}",
        format::bytes(sample.downloaded),
        format::speed(sample.speed.unwrap_or(0.0))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::download::presets::EffectiveSettings;

    fn spec(verify: bool) -> StartSpec {
        StartSpec {
            binary: "hydra".into(),
            url: url::Url::parse("https://example.com/big.iso").unwrap(),
            directory: "/tmp".into(),
            filename: "big.iso".into(),
            settings: EffectiveSettings {
                connections: 8,
                retries: 5,
                retry_delay_secs: 3,
                speed_limit_bps: Some(2_000_000),
                resume: true,
                verify,
                parallel_jobs: 2,
                notes: vec![],
            },
            checksum: Some("sha256:abc123".into()),
            resume: true,
            overwrite: false,
        }
    }

    #[test]
    fn parses_progress_lines() {
        let line = "ubuntu.iso 52.4% 2.62 GB 48.60 MB/s reqs=12 repairs=0";
        let sample = parse_progress_line(line).unwrap();
        assert_eq!(sample.downloaded, 2_620_000_000);
        assert!((sample.total.unwrap() as i64 - 5_000_000_000).abs() < 100_000_000);
        assert!((sample.speed.unwrap() - 48_600_000.0).abs() < 1.0);
    }

    #[test]
    fn parses_names_with_spaces() {
        let sample = parse_progress_line("my movie 10.0% 100.00 MB 1.00 MB/s reqs=1 repairs=0")
            .unwrap();
        assert_eq!(sample.downloaded, 100_000_000);
    }

    #[test]
    fn rejects_unrelated_lines() {
        assert!(parse_progress_line("hydra: connection refused").is_none());
        assert!(parse_progress_line("✓ done big.iso 5.00 GB 3.2s").is_none());
    }

    #[test]
    fn strips_ansi_sequences() {
        assert_eq!(strip_ansi("\x1b[31merror\x1b[0m"), "error");
        assert_eq!(strip_ansi("plain"), "plain");
    }

    #[test]
    fn command_uses_only_hydra_flags() {
        let plan = HydraBackend.command(&spec(true)).unwrap();
        let joined = plan.args.join(" ");
        assert!(joined.contains("-P /tmp"));
        assert!(joined.contains("-O big.iso"));
        assert!(joined.contains("-x 8"));
        assert!(joined.contains("-c"));
        assert!(joined.contains("--limit-rate 2000000"));
        assert!(joined.contains("--checksum sha256:abc123"));
        assert!(!joined.contains("--split"));
        assert!(joined.ends_with("https://example.com/big.iso"));
    }

    #[test]
    fn command_omits_checksum_when_verification_is_off() {
        let plan = HydraBackend.command(&spec(false)).unwrap();
        assert!(!plan.args.join(" ").contains("--checksum"));
    }

    #[test]
    fn meaningful_lines_are_filtered() {
        assert!(HydraBackend::is_meaningful_line("error: 404 Not Found"));
        assert!(!HydraBackend::is_meaningful_line("  drawing bar"));
    }
}
