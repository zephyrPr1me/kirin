//! Application state, user intent and persistence.
//!
//! The dashboard is the only screen. Every popup here is a small overlay that
//! returns to the same state when dismissed.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use url::Url;

use crate::backend::{BackendKind, BackendStatus};
use crate::config::Config;
use crate::download::job::{Job, JobStatus};
use crate::download::manager::{DownloadManager, JobControl, ManagerEvent, NewJob};
use crate::download::metadata::{self, RemoteMetadata};
use crate::download::presets::{CustomSettings, EffectiveSettings, PresetKind};
use crate::events::AppEvent;
use crate::logging::LogBuffer;
use crate::ui::components::TextInput;
use crate::utils::filesystem;
use crate::utils::validation::{sanitize_filename, validate_directory, validate_url};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Url,
    Queue,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastLevel {
    Info,
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub level: ToastLevel,
    pub born: Instant,
}

/// Fields of the add-download overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddField {
    Filename,
    Backend,
    Preset,
}

impl AddField {
    pub fn next(self) -> Self {
        match self {
            AddField::Filename => AddField::Backend,
            AddField::Backend => AddField::Preset,
            AddField::Preset => AddField::Filename,
        }
    }
}

/// A probed download waiting for confirmation.
#[derive(Debug, Clone)]
pub struct AddDraft {
    pub url: Url,
    pub metadata: RemoteMetadata,
    pub filename: TextInput,
    pub backend: BackendKind,
    pub preset: PresetKind,
    pub directory: PathBuf,
    pub field: AddField,
}

impl AddDraft {
    pub fn output(&self) -> PathBuf {
        self.directory
            .join(sanitize_filename(self.filename.value()))
    }

    pub fn exists(&self) -> bool {
        self.output().exists()
    }

    pub fn field_next(&mut self) {
        self.field = self.field.next();
    }

    pub fn cycle_backend(&mut self, forward: bool) {
        self.backend = if forward {
            self.backend.next()
        } else {
            self.backend.next().next()
        };
    }

    pub fn cycle_preset(&mut self, forward: bool) {
        self.preset = if forward {
            self.preset.next()
        } else {
            let mut p = self.preset;
            for _ in 0..PresetKind::ALL.len() - 1 {
                p = p.next();
            }
            p
        };
    }
}

/// Actions available from the selected-download menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobAction {
    TogglePause,
    Cancel,
    Retry,
    Remove,
}

impl JobAction {
    pub const ALL: [JobAction; 4] = [
        JobAction::TogglePause,
        JobAction::Cancel,
        JobAction::Retry,
        JobAction::Remove,
    ];

    pub fn label(self) -> &'static str {
        match self {
            JobAction::TogglePause => "Pause / Resume",
            JobAction::Cancel => "Cancel download",
            JobAction::Retry => "Retry download",
            JobAction::Remove => "Remove from queue",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            JobAction::TogglePause => "stop or continue this transfer",
            JobAction::Cancel => "stop and keep any partial file",
            JobAction::Retry => "restart a failed or cancelled job",
            JobAction::Remove => "drop the entry; files are untouched",
        }
    }
}

/// Editable fields of the CUSTOM preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomField {
    Connections,
    Retries,
    RetryDelay,
    SpeedLimit,
    Resume,
    Verify,
    Parallel,
}

impl CustomField {
    pub const ALL: [CustomField; 7] = [
        CustomField::Connections,
        CustomField::Retries,
        CustomField::RetryDelay,
        CustomField::SpeedLimit,
        CustomField::Resume,
        CustomField::Verify,
        CustomField::Parallel,
    ];

    pub fn label(self) -> &'static str {
        match self {
            CustomField::Connections => "Connections",
            CustomField::Retries => "Retry attempts",
            CustomField::RetryDelay => "Retry delay",
            CustomField::SpeedLimit => "Speed limit",
            CustomField::Resume => "Resume partial files",
            CustomField::Verify => "Integrity verification",
            CustomField::Parallel => "Parallel jobs",
        }
    }

    pub fn is_toggle(self) -> bool {
        matches!(self, CustomField::Resume | CustomField::Verify)
    }

    pub fn value(self, custom: &CustomSettings) -> String {
        match self {
            CustomField::Connections => format!("{}", custom.connections),
            CustomField::Retries => format!("{}", custom.retries),
            CustomField::RetryDelay => format!("{} s", custom.retry_delay_secs),
            CustomField::SpeedLimit => match custom.speed_limit_kib {
                Some(kib) => format!("{} KiB/s", kib),
                None => "Unlimited".to_string(),
            },
            CustomField::Resume => {
                if custom.resume { "On" } else { "Off" }.to_string()
            }
            CustomField::Verify => {
                if custom.verify { "On" } else { "Off" }.to_string()
            }
            CustomField::Parallel => format!("{}", custom.parallel_jobs),
        }
    }

    /// Move the value left/right. Steps are deliberately coarse.
    pub fn adjust(self, custom: &mut CustomSettings, forward: bool) {
        let step = if forward { 1i64 } else { -1i64 };
        match self {
            CustomField::Connections => {
                custom.connections = clamp_i64(custom.connections as i64 + step, 1, 16) as u8;
            }
            CustomField::Retries => {
                custom.retries = clamp_i64(custom.retries as i64 + step, 0, 50) as u32;
            }
            CustomField::RetryDelay => {
                custom.retry_delay_secs =
                    clamp_i64(custom.retry_delay_secs as i64 + step, 0, 300) as u64;
            }
            CustomField::SpeedLimit => {
                let current = custom.speed_limit_kib.unwrap_or(0) as i64;
                let next = clamp_i64(current + step * 256, 0, 1_024_000);
                custom.speed_limit_kib = if next == 0 { None } else { Some(next as u32) };
            }
            CustomField::Resume | CustomField::Verify => self.toggle(custom),
            CustomField::Parallel => {
                custom.parallel_jobs =
                    clamp_i64(custom.parallel_jobs as i64 + step, 1, 16) as u8;
            }
        }
    }

    pub fn toggle(self, custom: &mut CustomSettings) {
        match self {
            CustomField::Resume => custom.resume = !custom.resume,
            CustomField::Verify => custom.verify = !custom.verify,
            _ => {}
        }
    }
}

fn clamp_i64(value: i64, min: i64, max: i64) -> i64 {
    value.max(min).min(max)
}

/// Overlays shown above the dashboard.
#[derive(Debug, Clone)]
pub enum Popup {
    Backend { index: usize },
    Preset { index: usize },
    Directory { input: TextInput },
    Add(AddDraft),
    Confirm {
        title: String,
        message: String,
        action: ConfirmAction,
        yes: bool,
    },
    JobMenu { index: usize },
    Custom { index: usize },
    Help { scroll: usize },
    Logs { scroll: usize },
    Error { title: String, message: String },
}

#[derive(Debug, Clone)]
pub enum ConfirmAction {
    CancelJob(u64),
    RemoveJob(u64),
    Quit,
    Overwrite(Box<AddDraft>),
}

/// Persistent snapshot of the queue.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PersistedState {
    #[serde(default)]
    pub jobs: Vec<Job>,
    #[serde(default)]
    pub backend: Option<BackendKind>,
    #[serde(default)]
    pub preset: Option<PresetKind>,
    #[serde(default)]
    pub selected: Option<u64>,
}

pub fn state_path() -> PathBuf {
    filesystem::state_dir().join("state.json")
}

pub fn load_state() -> PersistedState {
    let path = state_path();
    match std::fs::read_to_string(&path) {
        Ok(text) => match serde_json::from_str::<PersistedState>(&text) {
            Ok(state) => state,
            Err(err) => {
                tracing::warn!(path = %path.display(), %err, "invalid state file, starting fresh");
                PersistedState::default()
            }
        },
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => PersistedState::default(),
        Err(err) => {
            tracing::warn!(path = %path.display(), %err, "cannot read state file");
            PersistedState::default()
        }
    }
}

impl PersistedState {
    pub fn save(&self) -> anyhow::Result<()> {
        let json = serde_json::to_vec_pretty(self)?;
        filesystem::write_atomic(&state_path(), &json)?;
        Ok(())
    }
}

/// The whole application.
pub struct App {
    pub config: Config,
    pub manager: DownloadManager,
    pub backends: Vec<BackendStatus>,
    pub backend: BackendKind,
    pub preset: PresetKind,
    pub custom: CustomSettings,
    pub url_input: TextInput,
    pub focus: Focus,
    pub popup: Option<Popup>,
    pub selected: Option<u64>,
    pub logs: LogBuffer,
    pub toast: Option<Toast>,
    pub should_quit: bool,
    pub dirty: bool,
    pub last_save: Instant,
    pub spinner: u64,
    pub last_error: Option<String>,

    pub(crate) manager_rx: UnboundedReceiver<ManagerEvent>,
    app_tx: UnboundedSender<AppEvent>,
    pub(crate) app_rx: UnboundedReceiver<AppEvent>,
    http: reqwest::Client,
    pub(crate) pending_probe: Option<(Url, Instant)>,
}

impl App {
    pub fn new(
        config: Config,
        backends: Vec<BackendStatus>,
        logs: LogBuffer,
        restored: PersistedState,
    ) -> Self {
        let (manager_tx, manager_rx) = tokio::sync::mpsc::unbounded_channel();
        let (app_tx, app_rx) = tokio::sync::mpsc::unbounded_channel();
        let manager = DownloadManager::new(
            manager_tx,
            config.download.max_concurrent,
            restored.jobs.clone(),
        );

        let custom = config.presets.custom;
        let backend = restored.backend.unwrap_or(config.backend);
        let preset = restored.preset.unwrap_or(config.default_preset);
        let http = metadata::client().unwrap_or_default();

        Self {
            config,
            manager,
            backends,
            backend,
            preset,
            custom,
            url_input: TextInput::new(),
            focus: Focus::Url,
            popup: None,
            selected: restored.selected,
            logs,
            toast: None,
            should_quit: false,
            dirty: false,
            last_save: Instant::now(),
            spinner: 0,
            last_error: None,
            manager_rx,
            app_tx,
            app_rx,
            http,
            pending_probe: None,
        }
    }

    pub fn installed_backends(&self) -> Vec<crate::backend::InstalledBackend> {
        self.backends
            .iter()
            .filter_map(|b| b.installed().cloned())
            .collect()
    }

    pub fn backend_status(&self, kind: BackendKind) -> Option<&BackendStatus> {
        self.backends.iter().find(|b| b.kind() == kind)
    }

    pub fn backend_ready(&self, kind: BackendKind) -> bool {
        self.backend_status(kind).map(|b| b.is_ready()).unwrap_or(false)
    }

    pub fn jobs_display(&self) -> Vec<Job> {
        let mut jobs = self.manager.jobs();
        jobs.reverse();
        jobs
    }

    pub fn selected_job(&self) -> Option<Job> {
        let id = self.selected?;
        self.manager.job(id)
    }

    pub fn ensure_selection(&mut self) {
        let jobs = self.jobs_display();
        let still_there = self
            .selected
            .map(|id| jobs.iter().any(|j| j.id == id))
            .unwrap_or(false);
        if !still_there {
            self.selected = jobs.first().map(|j| j.id);
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let jobs = self.jobs_display();
        if jobs.is_empty() {
            self.selected = None;
            return;
        }
        let index = self
            .selected
            .and_then(|id| jobs.iter().position(|j| j.id == id))
            .unwrap_or(0) as isize;
        let next = (index + delta).clamp(0, jobs.len() as isize - 1) as usize;
        self.selected = Some(jobs[next].id);
    }

    pub fn notify(&mut self, level: ToastLevel, text: impl Into<String>) {
        let text = text.into();
        match level {
            ToastLevel::Error => tracing::error!("{text}"),
            ToastLevel::Warning => tracing::warn!("{text}"),
            ToastLevel::Success | ToastLevel::Info => tracing::info!("{text}"),
        }
        self.toast = Some(Toast {
            text,
            level,
            born: Instant::now(),
        });
    }

    /// Open a blocking error overlay and log the same text.
    pub fn fail(&mut self, title: impl Into<String>, message: impl Into<String>) {
        let title = title.into();
        let message = message.into();
        tracing::error!("{title}: {message}");
        self.last_error = Some(message.clone());
        self.popup = Some(Popup::Error { title, message });
    }

    // -----------------------------------------------------------------------
    // Adding downloads
    // -----------------------------------------------------------------------

    pub fn submit_url(&mut self) {
        let raw = self.url_input.value().trim().to_string();
        let url = match validate_url(&raw) {
            Ok(url) => url,
            Err(err) => {
                self.fail("Invalid URL", err.to_string());
                return;
            }
        };
        if !self.backend_ready(self.backend) {
            let hint = self
                .backend_status(self.backend)
                .map(|b| b.hint())
                .unwrap_or_else(|| "backend not available".into());
            self.fail(
                "Backend unavailable",
                format!(
                    "{} cannot be used for new downloads: {hint}\nChoose another engine with [B].",
                    self.backend.name()
                ),
            );
            return;
        }

        self.pending_probe = Some((url.clone(), Instant::now()));
        self.notify(ToastLevel::Info, "checking metadata…");
        let client = self.http.clone();
        let tx = self.app_tx.clone();
        tokio::spawn(async move {
            let metadata = metadata::probe(&client, &url).await;
            let _ = tx.send(AppEvent::Probed { url, metadata });
        });
    }

    pub fn handle_app_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::Probed { url, metadata } => {
                let matches_pending = self
                    .pending_probe
                    .as_ref()
                    .map(|(pending, _)| pending == &url)
                    .unwrap_or(false);
                if !matches_pending {
                    return;
                }
                self.pending_probe = None;
                self.open_add_draft(url, metadata);
            }
        }
    }

    fn open_add_draft(&mut self, url: Url, metadata: RemoteMetadata) {
        if let Some(head_error) = metadata.head_error.clone() {
            self.notify(
                ToastLevel::Warning,
                format!("metadata warning: {head_error}"),
            );
        }
        let filename = if metadata.filename.is_empty() {
            "download".to_string()
        } else {
            metadata.filename.clone()
        };
        let draft = AddDraft {
            url,
            filename: TextInput::with_value(filename),
            backend: self.backend,
            preset: self.preset,
            directory: self.config.resolved_directory(),
            metadata,
            field: AddField::Filename,
        };
        self.popup = Some(Popup::Add(draft));
    }

    /// Apply the add overlay, asking before replacing an existing file.
    pub fn commit_add(&mut self, draft: AddDraft) {
        let filename = sanitize_filename(draft.filename.value());
        if filename.is_empty() {
            self.notify(ToastLevel::Warning, "filename cannot be empty");
            return;
        }
        if let Err(err) = filesystem::ensure_dir(&draft.directory) {
            self.fail(
                "Cannot use destination",
                format!("{}: {err}", draft.directory.display()),
            );
            return;
        }
        if draft.exists() {
            self.popup = Some(Popup::Confirm {
                title: "File already exists".into(),
                message: format!(
                    "{}\nexists already. Replace it when the download completes?",
                    draft.output().display()
                ),
                action: ConfirmAction::Overwrite(Box::new(draft)),
                yes: false,
            });
            return;
        }
        self.add_job(draft, false);
    }

    pub fn add_job(&mut self, mut draft: AddDraft, overwrite: bool) {
        let filename = sanitize_filename(draft.filename.value());
        if filename.is_empty() {
            self.notify(ToastLevel::Warning, "filename cannot be empty");
            return;
        }
        draft.filename.set(filename.clone());
        if let Err(err) = filesystem::ensure_dir(&draft.directory) {
            self.fail(
                "Cannot use destination",
                format!("{}: {err}", draft.directory.display()),
            );
            return;
        }
        if !self.backend_ready(draft.backend) {
            let hint = self
                .backend_status(draft.backend)
                .map(|b| b.hint())
                .unwrap_or_else(|| "backend not available".into());
            self.fail("Backend unavailable", hint);
            return;
        }

        // Refuse obviously impossible downloads early. The margin covers the
        // filesystem's own metadata and the engine's control files.
        if let Some(total) = draft.metadata.total {
            let margin = self.config.download.disk_space_margin_mib * 1024 * 1024;
            if let Some(free) = filesystem::available_space(&draft.directory) {
                if free < total.saturating_add(margin) {
                    self.fail(
                        "Not enough disk space",
                        format!(
                            "{} needs {} but only {} is free in {}",
                            crate::utils::format::bytes(total),
                            crate::utils::format::bytes(total),
                            crate::utils::format::bytes(free),
                            draft.directory.display()
                        ),
                    );
                    return;
                }
            }
        }

        let settings = EffectiveSettings::resolve(
            draft.preset,
            &self.custom,
            Some(&draft.metadata),
            &self.config.download,
        );
        let new_job = NewJob {
            url: draft.url.clone(),
            filename: filename.clone(),
            directory: draft.directory.clone(),
            backend: draft.backend,
            preset: draft.preset,
            settings,
            total: draft.metadata.total,
            checksum: None,
            overwrite,
        };
        let id = self.manager.add(new_job);
        self.selected = Some(id);
        self.popup = None;
        self.url_input.clear();
        self.focus = Focus::Queue;
        self.dirty = true;
        self.notify(
            ToastLevel::Success,
            format!("queued {filename} · {}", draft.backend.name()),
        );
        // Start immediately if capacity allows.
        self.manager.set_max_concurrent(self.config.download.max_concurrent);
    }

    // -----------------------------------------------------------------------
    // Job actions
    // -----------------------------------------------------------------------

    pub fn toggle_pause_selected(&mut self) {
        let Some(job) = self.selected_job() else {
            return;
        };
        match job.status {
            JobStatus::Downloading | JobStatus::Connecting | JobStatus::Retrying => {
                self.manager.control(job.id, JobControl::Pause);
                self.notify(ToastLevel::Info, format!("pausing {}", job.filename));
            }
            JobStatus::Paused | JobStatus::Waiting => {
                self.manager.control(job.id, JobControl::Resume);
                self.notify(ToastLevel::Info, format!("resuming {}", job.filename));
            }
            status => self.notify(
                ToastLevel::Warning,
                format!("{} cannot be paused ({})", job.filename, status.label()),
            ),
        }
        self.dirty = true;
    }

    pub fn request_cancel_selected(&mut self) {
        let Some(job) = self.selected_job() else {
            return;
        };
        if job.status.is_terminal() {
            self.notify(ToastLevel::Warning, "job has already finished");
            return;
        }
        self.popup = Some(Popup::Confirm {
            title: "Cancel download".into(),
            message: format!(
                "Cancel {}?\nAny partial file stays in {}",
                job.filename,
                job.directory.display()
            ),
            action: ConfirmAction::CancelJob(job.id),
            yes: false,
        });
    }

    pub fn request_remove_selected(&mut self) {
        let Some(job) = self.selected_job() else {
            return;
        };
        if job.status.is_active() {
            self.popup = Some(Popup::Confirm {
                title: "Remove running download".into(),
                message: format!(
                    "{} is still running.\nCancel it and remove it from the queue?",
                    job.filename
                ),
                action: ConfirmAction::RemoveJob(job.id),
                yes: false,
            });
        } else {
            self.manager.remove(job.id);
            self.selected = None;
            self.ensure_selection();
            self.dirty = true;
        }
    }

    pub fn retry_selected(&mut self) {
        let Some(job) = self.selected_job() else {
            return;
        };
        if self.manager.retry(job.id) {
            self.notify(ToastLevel::Info, format!("requeued {}", job.filename));
            self.dirty = true;
        } else {
            self.notify(ToastLevel::Warning, "only finished jobs can be retried");
        }
    }

    pub fn execute_job_action(&mut self, action: JobAction) {
        match action {
            JobAction::TogglePause => self.toggle_pause_selected(),
            JobAction::Cancel => self.request_cancel_selected(),
            JobAction::Retry => self.retry_selected(),
            JobAction::Remove => self.request_remove_selected(),
        }
    }

    pub fn confirm(&mut self, action: ConfirmAction) {
        match action {
            ConfirmAction::CancelJob(id) => {
                self.manager.control(id, JobControl::Cancel);
                self.notify(ToastLevel::Info, "download cancelled");
                self.dirty = true;
            }
            ConfirmAction::RemoveJob(id) => {
                self.manager.remove(id);
                self.selected = None;
                self.ensure_selection();
                self.dirty = true;
            }
            ConfirmAction::Quit => {
                self.should_quit = true;
            }
            ConfirmAction::Overwrite(draft) => {
                self.add_job(*draft, true);
            }
        }
        if !self.should_quit {
            self.popup = None;
        }
    }

    pub fn request_quit(&mut self) {
        if self.manager.active_count() > 0 {
            self.popup = Some(Popup::Confirm {
                title: "Quit KIRIN".into(),
                message: format!(
                    "{} download(s) are running.\nThey will be stopped and can be resumed on the next launch.",
                    self.manager.active_count()
                ),
                action: ConfirmAction::Quit,
                yes: false,
            });
        } else {
            self.should_quit = true;
        }
    }

    pub fn clear_finished(&mut self) {
        let removed = self.manager.clear_finished();
        self.ensure_selection();
        self.dirty = true;
        self.notify(
            ToastLevel::Info,
            match removed {
                0 => "nothing finished to clear".to_string(),
                n => format!("cleared {n} finished job(s) from the list"),
            },
        );
    }

    // -----------------------------------------------------------------------
    // Settings
    // -----------------------------------------------------------------------

    pub fn apply_backend(&mut self, kind: BackendKind) {
        self.backend = kind;
        self.config.backend = kind;
        self.dirty = true;
        self.notify(ToastLevel::Info, format!("backend: {}", kind.name()));
    }

    pub fn apply_preset(&mut self, preset: PresetKind) {
        self.preset = preset;
        self.config.default_preset = preset;
        self.dirty = true;
        self.notify(
            ToastLevel::Info,
            format!("preset: {} — {}", preset.label(), preset.description()),
        );
    }

    pub fn set_directory(&mut self, raw: &str) -> Result<(), String> {
        let path = validate_directory(raw)?;
        if let Err(err) = filesystem::ensure_dir(&path) {
            return Err(format!("cannot create {}: {err}", path.display()));
        }
        self.config.download_directory = path;
        self.dirty = true;
        let label = filesystem::contract_tilde(&self.config.resolved_directory());
        self.notify(ToastLevel::Info, format!("save to {label}"));
        Ok(())
    }

    pub fn resolve_settings(&self, preset: PresetKind, metadata: Option<&RemoteMetadata>) -> EffectiveSettings {
        EffectiveSettings::resolve(preset, &self.custom, metadata, &self.config.download)
    }

    // -----------------------------------------------------------------------
    // Periodic work, persistence
    // -----------------------------------------------------------------------

    pub fn tick(&mut self) {
        self.spinner = self.spinner.wrapping_add(1);
        self.ensure_selection();
        if let Some(toast) = &self.toast {
            if toast.born.elapsed() > Duration::from_secs(5) {
                self.toast = None;
            }
        }
        if let Some((url, started)) = &self.pending_probe {
            if started.elapsed() > Duration::from_secs(45) {
                let url = url.to_string();
                self.pending_probe = None;
                self.notify(
                    ToastLevel::Warning,
                    format!("metadata probe timed out for {url}"),
                );
            }
        }
        if self.dirty && self.last_save.elapsed() > Duration::from_secs(4) {
            self.save();
            self.last_save = Instant::now();
            self.dirty = false;
        }
    }

    pub fn handle_manager_event(&mut self, event: ManagerEvent) {
        match event {
            ManagerEvent::JobChanged(_) => {
                self.dirty = true;
            }
            ManagerEvent::JobFinished { id, status, error } => {
                self.dirty = true;
                match status {
                    JobStatus::Completed => {
                        if let Some(job) = self.manager.job(id) {
                            self.notify(
                                ToastLevel::Success,
                                format!("completed {}", job.filename),
                            );
                        }
                    }
                    JobStatus::Failed => {
                        self.notify(
                            ToastLevel::Error,
                            format!(
                                "download failed: {}",
                                error.unwrap_or_else(|| "engine error".into())
                            ),
                        );
                    }
                    _ => {}
                }
            }
        }
    }

    /// Persist config and queue state.
    pub fn save(&mut self) {
        self.config.presets.custom = self.custom;
        if let Err(err) = self.config.save() {
            tracing::warn!(%err, "could not save config");
        }
        self.manager.trim_history(self.config.history_limit);
        let snapshot = PersistedState {
            jobs: self.manager.persisted_jobs(),
            backend: Some(self.backend),
            preset: Some(self.preset),
            selected: self.selected,
        };
        if let Err(err) = snapshot.save() {
            tracing::warn!(%err, "could not save queue state");
        } else {
            tracing::debug!(jobs = snapshot.jobs.len(), "state saved");
        }
    }

    /// Final save after workers have been stopped.
    pub fn save_final(&mut self) {
        self.save();
        tracing::info!("KIRIN state saved");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn custom() -> CustomSettings {
        CustomSettings::default()
    }

    #[test]
    fn add_fields_cycle() {
        assert_eq!(AddField::Filename.next(), AddField::Backend);
        assert_eq!(AddField::Backend.next(), AddField::Preset);
        assert_eq!(AddField::Preset.next(), AddField::Filename);
    }

    #[test]
    fn custom_fields_clamp() {
        let mut c = custom();
        for _ in 0..40 {
            CustomField::Connections.adjust(&mut c, true);
        }
        assert_eq!(c.connections, 16);
        for _ in 0..40 {
            CustomField::Connections.adjust(&mut c, false);
        }
        assert_eq!(c.connections, 1);

        CustomField::Resume.toggle(&mut c);
        assert!(!c.resume);
    }

    #[test]
    fn speed_limit_cycles_through_unlimited() {
        let mut c = custom();
        c.speed_limit_kib = Some(256);
        CustomField::SpeedLimit.adjust(&mut c, false);
        assert_eq!(c.speed_limit_kib, None);
        CustomField::SpeedLimit.adjust(&mut c, true);
        assert_eq!(c.speed_limit_kib, Some(256));
    }

    #[test]
    fn custom_labels_are_human_readable() {
        let c = custom();
        assert_eq!(CustomField::Resume.value(&c), "On");
        assert_eq!(CustomField::SpeedLimit.value(&c), "Unlimited");
        assert!(CustomField::Connections.label().contains("Connections"));
    }
}
