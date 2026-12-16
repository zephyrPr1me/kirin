//! The `DownloadBackend` trait and the types that cross the UI/engine boundary.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tokio::process::Command;
use url::Url;

use crate::backend::BackendKind;
use crate::download::presets::EffectiveSettings;

/// What an engine can actually do. The UI reads this instead of assuming that
/// both engines behave the same.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Capabilities {
    /// Live byte counters and speed.
    pub live_progress: bool,
    /// A pause that keeps the transfer alive (aria2) rather than stopping it.
    pub true_pause: bool,
    pub resume: bool,
    pub speed_limit: bool,
    pub checksum: bool,
    /// Whether the retry count can be configured per download.
    pub retry_control: bool,
    /// Whether a local JSON-RPC control channel is used.
    pub rpc: bool,
}

impl Capabilities {
    /// Human notes about anything the engine cannot do, shown in the picker.
    pub fn limitations(&self, kind: BackendKind) -> Vec<&'static str> {
        let mut out = Vec::new();
        if !self.true_pause {
            out.push("pause stops the process; resume continues the partial file");
        }
        if !self.retry_control {
            out.push("retry count is managed by the engine");
        }
        if matches!(kind, BackendKind::Hydra) {
            out.push("no local RPC; progress is parsed from engine output");
        }
        out
    }
}

/// A backend that was found and verified on this machine.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InstalledBackend {
    pub kind: BackendKind,
    pub path: PathBuf,
    pub version: String,
}

impl InstalledBackend {
    pub fn capabilities(&self) -> Capabilities {
        crate::backend::backend_for(self.kind).capabilities()
    }

    pub fn version_short(&self) -> String {
        self.version.chars().take(48).collect()
    }
}

/// Everything one transfer needs.
#[derive(Debug, Clone)]
pub struct StartSpec {
    pub binary: PathBuf,
    pub url: Url,
    pub directory: PathBuf,
    pub filename: String,
    pub settings: EffectiveSettings,
    pub checksum: Option<String>,
    /// Resume an existing partial file when the engine supports it.
    pub resume: bool,
    /// Allow overwriting an existing destination (the UI asks first).
    pub overwrite: bool,
}

impl StartSpec {
    pub fn output(&self) -> PathBuf {
        self.directory.join(&self.filename)
    }

    pub fn url_str(&self) -> String {
        self.url.to_string()
    }
}

/// A process invocation, built by an adapter and spawned by the manager.
#[derive(Debug, Clone)]
pub struct CommandPlan {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

impl CommandPlan {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
        }
    }

    pub fn arg(mut self, arg: impl Into<String>) -> Self {
        self.args.push(arg.into());
        self
    }

    pub fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.args.extend(args.into_iter().map(Into::into));
        self
    }

    pub fn env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.push((key.into(), value.into()));
        self
    }

    pub fn cwd(mut self, dir: impl Into<PathBuf>) -> Self {
        self.cwd = Some(dir.into());
        self
    }

    /// A ready-to-spawn Tokio command with piped output and no stdin.
    pub fn command(&self) -> Command {
        let mut cmd = Command::new(&self.program);
        cmd.args(&self.args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        for (key, value) in &self.env {
            cmd.env(key, value);
        }
        if let Some(cwd) = &self.cwd {
            cmd.current_dir(cwd);
        }
        cmd
    }

    /// Render the command for logs (secrets are the caller's responsibility).
    pub fn display(&self) -> String {
        let mut out = self.program.display().to_string();
        for arg in &self.args {
            out.push(' ');
            if arg.contains(' ') {
                out.push('"');
                out.push_str(arg);
                out.push('"');
            } else {
                out.push_str(arg);
            }
        }
        out
    }
}

/// Engine-agnostic progress sample produced by an adapter.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProgressSample {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed: Option<f64>,
    pub connections: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    #[error("{kind} is not installed or could not be verified")]
    BinaryMissing { kind: BackendKind },
    #[error("invalid settings for {kind}: {reason}")]
    InvalidSettings { kind: BackendKind, reason: String },
    #[error("could not build the {kind} command: {reason}")]
    PlanFailed { kind: BackendKind, reason: String },
    #[error("{kind} failed: {reason}")]
    Engine { kind: BackendKind, reason: String },
    #[error("RPC error: {0}")]
    Rpc(String),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

/// Trait implemented by every engine adapter.
///
/// The manager uses concrete launch plans for aria2 because it speaks JSON-RPC;
/// this trait still defines the shared contract (capabilities, command building)
/// that keeps new engines pluggable without touching the UI.
pub trait DownloadBackend: Send + Sync {
    fn kind(&self) -> BackendKind;
    fn capabilities(&self) -> Capabilities;
    fn command(&self, spec: &StartSpec) -> Result<CommandPlan, BackendError>;
}

/// Reserve a port for the aria2 RPC listener.
///
/// Binding port 0 and dropping the listener gives the kernel's next free port.
/// A tiny race remains between the drop and aria2's bind; aria2 reports a bind
/// failure, and the job fails with a clear message rather than hanging.
pub fn preferred_port() -> u16 {
    use std::net::TcpListener;
    TcpListener::bind(("127.0.0.1", 0))
        .and_then(|l| l.local_addr())
        .map(|addr| addr.port())
        .unwrap_or(6800)
}

/// Helper used by adapters to keep partial paths predictable in logs.
pub fn partial_note(path: &Path) -> String {
    match path.extension() {
        Some(ext) => format!("{}.part ({})", path.display(), ext.to_string_lossy()),
        None => format!("{}.part", path.display()),
    }
}
