//! One queued download: identity, settings and live state.

use std::collections::VecDeque;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::backend::BackendKind;
use crate::download::presets::{EffectiveSettings, PresetKind};
use crate::download::progress::ProgressState;
use crate::utils::filesystem::host_label;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobStatus {
    Waiting,
    Connecting,
    Downloading,
    Paused,
    Retrying,
    Verifying,
    Completed,
    Failed,
    Cancelled,
}

impl JobStatus {
    pub fn is_active(self) -> bool {
        matches!(
            self,
            JobStatus::Connecting
                | JobStatus::Downloading
                | JobStatus::Retrying
                | JobStatus::Verifying
        )
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            JobStatus::Completed | JobStatus::Failed | JobStatus::Cancelled
        )
    }

    pub fn is_pausable(self) -> bool {
        matches!(
            self,
            JobStatus::Connecting | JobStatus::Downloading | JobStatus::Retrying
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            JobStatus::Waiting => "Waiting",
            JobStatus::Connecting => "Connecting",
            JobStatus::Downloading => "Downloading",
            JobStatus::Paused => "Paused",
            JobStatus::Retrying => "Retrying",
            JobStatus::Verifying => "Verifying",
            JobStatus::Completed => "Completed",
            JobStatus::Failed => "Failed",
            JobStatus::Cancelled => "Cancelled",
        }
    }

    pub fn symbol(self) -> char {
        match self {
            JobStatus::Waiting => '◷',
            JobStatus::Connecting => '◈',
            JobStatus::Downloading => '◉',
            JobStatus::Paused => 'Ⅱ',
            JobStatus::Retrying => '↻',
            JobStatus::Verifying => '≣',
            JobStatus::Completed => '✓',
            JobStatus::Failed => '✗',
            JobStatus::Cancelled => '⊘',
        }
    }

    pub fn ascii_symbol(self) -> char {
        match self {
            JobStatus::Waiting => 'o',
            JobStatus::Connecting => '>',
            JobStatus::Downloading => 'v',
            JobStatus::Paused => '=',
            JobStatus::Retrying => '~',
            JobStatus::Verifying => '#',
            JobStatus::Completed => '+',
            JobStatus::Failed => 'x',
            JobStatus::Cancelled => '-',
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Job {
    pub id: u64,
    pub url: String,
    pub filename: String,
    pub directory: PathBuf,
    /// Absolute destination path.
    pub output: PathBuf,
    pub backend: BackendKind,
    pub preset: PresetKind,
    pub settings: EffectiveSettings,
    pub status: JobStatus,
    pub progress: ProgressState,
    pub error: Option<String>,
    /// Last few engine output lines, shown when a job fails.
    pub engine_log: VecDeque<String>,
    pub created_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub attempt: u32,
    /// The user confirmed replacing an existing destination file.
    #[serde(default)]
    pub overwrite: bool,
    /// Expected digest, when the origin advertises one.
    pub checksum: Option<String>,
}

impl Job {
    pub fn new(
        id: u64,
        url: String,
        output: PathBuf,
        backend: BackendKind,
        preset: PresetKind,
        settings: EffectiveSettings,
        total: Option<u64>,
        checksum: Option<String>,
    ) -> Self {
        let directory = output
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let filename = output
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "download".to_string());
        let mut progress = ProgressState::default();
        progress.total = total;
        Self {
            id,
            url,
            filename,
            directory,
            output,
            backend,
            preset,
            settings,
            status: JobStatus::Waiting,
            progress,
            error: None,
            engine_log: VecDeque::with_capacity(40),
            created_at: Utc::now(),
            finished_at: None,
            attempt: 0,
            overwrite: false,
            checksum,
        }
    }

    pub fn host(&self) -> String {
        host_label(&self.url)
    }

    pub fn status_line(&self) -> String {
        match self.status {
            JobStatus::Downloading | JobStatus::Connecting | JobStatus::Verifying => {
                format!("{}  {}", self.status.label(), self.progress.percent_label())
            }
            JobStatus::Retrying => format!("Retrying (#{})", self.attempt),
            JobStatus::Completed => "Completed".to_string(),
            JobStatus::Failed => "Failed".to_string(),
            JobStatus::Cancelled => "Cancelled".to_string(),
            JobStatus::Paused => "Paused".to_string(),
            JobStatus::Waiting => "Queued".to_string(),
        }
    }

    pub fn fraction(&self) -> f64 {
        self.progress.percent().map(|p| p / 100.0).unwrap_or(0.0)
    }

    pub fn push_log(&mut self, line: impl Into<String>) {
        let line = line.into();
        if line.trim().is_empty() {
            return;
        }
        self.engine_log.push_back(line);
        while self.engine_log.len() > 40 {
            self.engine_log.pop_front();
        }
    }

    pub fn last_log(&self) -> Option<&str> {
        self.engine_log.back().map(|s| s.as_str())
    }

    /// True when the job can be started from the queue.
    pub fn is_startable(&self) -> bool {
        matches!(self.status, JobStatus::Waiting)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_job() -> Job {
        Job::new(
            1,
            "https://example.com/file.zip".into(),
            PathBuf::from("/tmp/file.zip"),
            BackendKind::Aria2c,
            PresetKind::Smart,
            EffectiveSettings {
                connections: 4,
                retries: 5,
                retry_delay_secs: 3,
                speed_limit_bps: None,
                resume: true,
                verify: false,
                parallel_jobs: 2,
                notes: Vec::new(),
            },
            Some(100),
            None,
        )
    }

    #[test]
    fn derives_filename_and_directory() {
        let job = sample_job();
        assert_eq!(job.filename, "file.zip");
        assert_eq!(job.directory, PathBuf::from("/tmp"));
        assert_eq!(job.host(), "example.com");
    }

    #[test]
    fn engine_log_is_bounded() {
        let mut job = sample_job();
        for i in 0..100 {
            job.push_log(format!("line {i}"));
        }
        assert_eq!(job.engine_log.len(), 40);
        assert!(job.last_log().unwrap().contains("99"));
    }

    #[test]
    fn status_classification() {
        assert!(JobStatus::Downloading.is_active());
        assert!(!JobStatus::Paused.is_active());
        assert!(JobStatus::Completed.is_terminal());
        assert!(JobStatus::Downloading.is_pausable());
        assert!(!JobStatus::Waiting.is_pausable());
    }
}
