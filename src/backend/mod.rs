//! Backend abstraction and engine detection.

pub mod aria2;
pub mod detection;
pub mod hydra;
pub mod process;
pub mod traits;

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::backend::traits::{BackendError, CommandPlan, DownloadBackend, StartSpec};

pub use detection::{detect, detect_all, BackendStatus};
pub use traits::{Capabilities, InstalledBackend};

/// The engines KIRIN can drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum BackendKind {
    #[default]
    Aria2c,
    Hydra,
}

impl BackendKind {
    pub const ALL: [BackendKind; 2] = [BackendKind::Aria2c, BackendKind::Hydra];

    pub fn id(self) -> &'static str {
        match self {
            BackendKind::Aria2c => "aria2c",
            BackendKind::Hydra => "hydra",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            BackendKind::Aria2c => "aria2c",
            BackendKind::Hydra => "Hydra",
        }
    }

    pub fn full_name(self) -> &'static str {
        match self {
            BackendKind::Aria2c => "aria2c — reliable multi-connection engine",
            BackendKind::Hydra => "Hydra Download Manager — adaptive engine",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            BackendKind::Aria2c => "Mature, configurable, segmented downloads over JSON-RPC",
            BackendKind::Hydra => "Adaptive concurrency, range stealing, stall detection",
        }
    }

    /// Binary names tried on `$PATH`, most specific first.
    pub fn binaries(self) -> &'static [&'static str] {
        match self {
            BackendKind::Aria2c => &["aria2c"],
            // `hya` is the HDM short name and avoids a collision with THC-Hydra.
            BackendKind::Hydra => &["hya", "hydra"],
        }
    }

    pub fn next(self) -> Self {
        match self {
            BackendKind::Aria2c => BackendKind::Hydra,
            BackendKind::Hydra => BackendKind::Aria2c,
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.id() == id)
    }
}

impl fmt::Display for BackendKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Construct the adapter for a backend.
pub fn backend_for(kind: BackendKind) -> Box<dyn DownloadBackend> {
    match kind {
        BackendKind::Aria2c => Box::new(aria2::Aria2Backend),
        BackendKind::Hydra => Box::new(hydra::HydraBackend),
    }
}

/// The launch plan for a job, chosen by the adapter.
pub enum LaunchPlan {
    /// Spawn a process and parse its output.
    Process(CommandPlan),
    /// Start a local JSON-RPC daemon and drive the transfer over it.
    Aria2Rpc {
        daemon: CommandPlan,
        port: u16,
        secret: String,
        options: serde_json::Map<String, serde_json::Value>,
    },
}

/// Build a launch plan for a backend.
///
/// aria2 is driven through a private localhost JSON-RPC channel (real pause,
/// live counters); Hydra is driven as a normal CLI process.
pub fn plan_for(kind: BackendKind, spec: &StartSpec) -> Result<LaunchPlan, BackendError> {
    match kind {
        BackendKind::Aria2c => {
            let port = traits::preferred_port();
            let secret = process::new_secret();
            let daemon = aria2::daemon_plan(&spec.binary, port, &secret);
            let options = aria2::download_options(spec)?;
            Ok(LaunchPlan::Aria2Rpc {
                daemon,
                port,
                secret,
                options,
            })
        }
        BackendKind::Hydra => {
            let plan = hydra::HydraBackend.command(spec)?;
            Ok(LaunchPlan::Process(plan))
        }
    }
}
