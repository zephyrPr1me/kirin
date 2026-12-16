//! Download domain: jobs, queue manager, profiles and progress.

pub mod job;
pub mod manager;
pub mod metadata;
pub mod presets;
pub mod progress;

pub use job::{Job, JobStatus};
pub use manager::{DownloadManager, ManagerEvent, NewJob};
pub use presets::{CustomSettings, EffectiveSettings, PresetKind};
