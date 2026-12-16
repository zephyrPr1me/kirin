//! Process and secret helpers shared by the engine adapters.

use std::path::Path;
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::process::{Child, Command};

use crate::backend::traits::CommandPlan;

/// Spawn a planned command with piped output.
pub fn spawn(plan: &CommandPlan) -> std::io::Result<Child> {
    plan.command().spawn()
}

/// Ask a child to stop, then kill it if it does not exit in time.
pub async fn terminate(child: &mut Child, grace: Duration) {
    // `kill_on_drop` already covers the drop case; this is the polite path.
    let _ = child.start_kill();
    let _ = tokio::time::timeout(grace, child.wait()).await;
    let _ = child.kill().await;
}

/// Run a short helper command and return its combined output text.
pub async fn run_capture(program: &Path, args: &[&str], timeout: Duration) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(timeout, cmd.output())
        .await
        .map_err(|_| "command timed out".to_string())?
        .map_err(|e| e.to_string())?;
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    Ok(text)
}

/// A fresh RPC secret. 32 random bytes, hex encoded and hashed.
pub fn new_secret() -> String {
    let mut raw = [0u8; 32];
    if getrandom::fill(&mut raw).is_err() {
        // Extremely unlikely on Linux; the timestamp keeps the port unusable
        // by an unrelated local process even in that case.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        raw[..16].copy_from_slice(&nanos.to_le_bytes());
        raw[16..].copy_from_slice(&(std::process::id() as u128).to_le_bytes());
    }
    let digest = Sha256::digest(raw);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// The last `n` non-empty lines of a captured output, for error messages.
pub fn tail_lines(text: &str, n: usize) -> Vec<String> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .rev()
        .take(n)
        .map(|l| l.to_string())
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_long_and_unique() {
        let a = new_secret();
        let b = new_secret();
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
    }

    #[test]
    fn tail_keeps_the_last_lines() {
        assert_eq!(tail_lines("a\nb\n\nc\n", 2), vec!["b", "c"]);
    }
}
