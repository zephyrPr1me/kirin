//! The download queue: shared state plus one worker task per running job.
//!
//! The queue runs independently of the TUI. Each worker owns its engine process
//! (or its private aria2 RPC daemon), updates the shared job state, and reports
//! completion through an event channel. The UI never blocks on an engine.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::Utc;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::sync::mpsc;
use url::Url;

use crate::backend::aria2::Aria2Rpc;
use crate::backend::traits::{InstalledBackend, ProgressSample, StartSpec};
use crate::backend::{self, BackendKind, LaunchPlan};
use crate::download::job::{Job, JobStatus};
use crate::download::presets::{EffectiveSettings, PresetKind};

/// A download requested by the UI.
#[derive(Debug, Clone)]
pub struct NewJob {
    pub url: Url,
    pub filename: String,
    pub directory: PathBuf,
    pub backend: BackendKind,
    pub preset: PresetKind,
    pub settings: EffectiveSettings,
    pub total: Option<u64>,
    pub checksum: Option<String>,
    /// The user confirmed replacing an existing file.
    pub overwrite: bool,
}

/// Messages from a worker to the UI loop.
#[derive(Debug, Clone)]
pub enum ManagerEvent {
    JobChanged(u64),
    JobFinished {
        id: u64,
        status: JobStatus,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Copy)]
pub enum JobControl {
    Pause,
    Resume,
    Cancel,
    /// Stop the transfer but leave it resumable (application exit).
    Suspend,
}

struct Shared {
    jobs: BTreeMap<u64, Job>,
    next_id: u64,
    controls: HashMap<u64, mpsc::UnboundedSender<JobControl>>,
    running: HashSet<u64>,
    backends: HashMap<BackendKind, InstalledBackend>,
    max_concurrent: usize,
    shutting_down: bool,
}

impl Shared {
    fn job_mut(&mut self, id: u64) -> Option<&mut Job> {
        self.jobs.get_mut(&id)
    }
}

/// Shared, cloneable handle to the queue.
pub struct DownloadManager {
    shared: Arc<Mutex<Shared>>,
    events: mpsc::UnboundedSender<ManagerEvent>,
}

impl DownloadManager {
    pub fn new(
        events: mpsc::UnboundedSender<ManagerEvent>,
        max_concurrent: usize,
        restored: Vec<Job>,
    ) -> Self {
        let next_id = restored.iter().map(|j| j.id).max().unwrap_or(0) + 1;
        let mut shared = Shared {
            jobs: BTreeMap::new(),
            next_id,
            controls: HashMap::new(),
            running: HashSet::new(),
            backends: HashMap::new(),
            max_concurrent: max_concurrent.clamp(1, 16),
            shutting_down: false,
        };
        for mut job in restored {
            // Anything that was mid-flight when the process died is resumable.
            if job.status.is_active() || job.status == JobStatus::Waiting {
                job.status = JobStatus::Paused;
            }
            job.progress.speed = 0.0;
            shared.jobs.insert(job.id, job);
        }
        Self {
            shared: Arc::new(Mutex::new(shared)),
            events,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn set_backends(&self, backends: Vec<InstalledBackend>) {
        let mut shared = self.lock();
        shared.backends = backends.into_iter().map(|b| (b.kind, b)).collect();
    }

    pub fn backend(&self, kind: BackendKind) -> Option<InstalledBackend> {
        self.lock().backends.get(&kind).cloned()
    }

    pub fn set_max_concurrent(&self, value: usize) {
        self.lock().max_concurrent = value.clamp(1, 16);
    }

    pub fn max_concurrent(&self) -> usize {
        self.lock().max_concurrent
    }

    pub fn add(&self, draft: NewJob) -> u64 {
        let mut shared = self.lock();
        let id = shared.next_id;
        shared.next_id += 1;
        let output = draft.directory.join(&draft.filename);
        let mut job = Job::new(
            id,
            draft.url.to_string(),
            output,
            draft.backend,
            draft.preset,
            draft.settings,
            draft.total,
            draft.checksum,
        );
        job.overwrite = draft.overwrite;
        shared.jobs.insert(id, job);
        let _ = self.events.send(ManagerEvent::JobChanged(id));
        id
    }

    pub fn jobs(&self) -> Vec<Job> {
        self.lock().jobs.values().cloned().collect()
    }

    pub fn job(&self, id: u64) -> Option<Job> {
        self.lock().jobs.get(&id).cloned()
    }

    pub fn len(&self) -> usize {
        self.lock().jobs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn active_count(&self) -> usize {
        self.lock()
            .jobs
            .values()
            .filter(|j| j.status.is_active())
            .count()
    }

    pub fn has_unfinished(&self) -> bool {
        self.lock().jobs.values().any(|j| !j.status.is_terminal())
    }

    /// Apply a control command, degrading gracefully when the job is not running.
    pub fn control(&self, id: u64, control: JobControl) {
        let mut shared = self.lock();
        let Some(status) = shared.jobs.get(&id).map(|j| j.status) else {
            return;
        };
        match control {
            JobControl::Pause => {
                if status.is_pausable() {
                    if let Some(tx) = shared.controls.get(&id) {
                        let _ = tx.send(JobControl::Pause);
                    }
                    if let Some(job) = shared.job_mut(id) {
                        job.status = JobStatus::Paused;
                        job.progress.idle_sample();
                    }
                } else if status == JobStatus::Waiting {
                    if let Some(job) = shared.job_mut(id) {
                        job.status = JobStatus::Paused;
                    }
                }
            }
            JobControl::Resume => {
                if status == JobStatus::Paused {
                    if let Some(tx) = shared.controls.get(&id) {
                        // aria2 is still running with the transfer paused: unpause
                        // it in place instead of spawning a second worker.
                        let _ = tx.send(JobControl::Resume);
                        if let Some(job) = shared.job_mut(id) {
                            job.status = JobStatus::Downloading;
                            job.error = None;
                        }
                    } else if let Some(job) = shared.job_mut(id) {
                        // Hydra's worker exited on pause; re-enter the queue and
                        // resume from the partial file with `-c`.
                        job.status = JobStatus::Waiting;
                        job.error = None;
                    }
                }
            }
            JobControl::Cancel => {
                if status.is_terminal() {
                    return;
                }
                if let Some(tx) = shared.controls.get(&id) {
                    let _ = tx.send(JobControl::Cancel);
                }
                if let Some(job) = shared.job_mut(id) {
                    job.status = JobStatus::Cancelled;
                    job.finished_at = Some(Utc::now());
                    job.progress.speed = 0.0;
                }
            }
            JobControl::Suspend => {
                if let Some(tx) = shared.controls.get(&id) {
                    let _ = tx.send(JobControl::Suspend);
                }
            }
        }
    }

    /// Put a failed or cancelled job back into the queue.
    pub fn retry(&self, id: u64) -> bool {
        let mut shared = self.lock();
        let Some(job) = shared.job_mut(id) else {
            return false;
        };
        if !job.status.is_terminal() {
            return false;
        }
        job.status = JobStatus::Waiting;
        job.error = None;
        job.finished_at = None;
        job.attempt = 0;
        job.engine_log.clear();
        job.progress.reset();
        if job.progress.total.is_none() {
            // The total was never known; the engine will report it.
        }
        true
    }

    /// Remove a job from the queue, cancelling it first when necessary.
    pub fn remove(&self, id: u64) -> bool {
        let mut shared = self.lock();
        if let Some(tx) = shared.controls.get(&id) {
            let _ = tx.send(JobControl::Cancel);
        }
        shared.controls.remove(&id);
        shared.running.remove(&id);
        shared.jobs.remove(&id).is_some()
    }

    pub fn clear_finished(&self) -> usize {
        let mut shared = self.lock();
        let finished: Vec<u64> = shared
            .jobs
            .values()
            .filter(|j| j.status.is_terminal())
            .map(|j| j.id)
            .collect();
        for id in &finished {
            shared.jobs.remove(id);
        }
        finished.len()
    }

    /// Start waiting jobs while there is capacity. Called by the UI loop and
    /// after every completion.
    pub async fn pump(&self) {
        let mut starts: Vec<(Job, InstalledBackend, mpsc::UnboundedReceiver<JobControl>)> =
            Vec::new();
        {
            let mut shared = self.lock();
            if shared.shutting_down {
                return;
            }
            loop {
                if shared.running.len() >= shared.max_concurrent {
                    break;
                }
                let candidate = shared
                    .jobs
                    .values()
                    .find(|j| j.status == JobStatus::Waiting && !shared.running.contains(&j.id))
                    .map(|j| j.id);
                let Some(id) = candidate else { break };

                let backend = shared.jobs.get(&id).map(|j| j.backend);
                let installed = backend.and_then(|kind| shared.backends.get(&kind).cloned());
                let Some(job) = shared.jobs.get(&id).cloned() else {
                    break;
                };

                match installed {
                    Some(installed) => {
                        let (tx, rx) = mpsc::unbounded_channel();
                        shared.running.insert(id);
                        shared.controls.insert(id, tx);
                        starts.push((job, installed, rx));
                    }
                    None => {
                        if let Some(job) = shared.job_mut(id) {
                            job.status = JobStatus::Failed;
                            job.error = Some(format!(
                                "{} is not installed or could not be verified",
                                job.backend.name()
                            ));
                            job.finished_at = Some(Utc::now());
                        }
                        let _ = self.events.send(ManagerEvent::JobFinished {
                            id,
                            status: JobStatus::Failed,
                            error: Some(format!(
                                "{} backend is unavailable",
                                backend.map(|b| b.name()).unwrap_or("download")
                            )),
                        });
                    }
                }
            }
        }

        for (job, installed, controls) in starts {
            let shared = self.shared.clone();
            let events = self.events.clone();
            tokio::spawn(async move {
                run_job(shared, events, job, installed, controls).await;
            });
        }
    }

    /// Stop every worker and leave unfinished jobs resumable.
    pub async fn shutdown(&self) {
        let ids: Vec<(u64, mpsc::UnboundedSender<JobControl>)> = {
            let mut shared = self.lock();
            shared.shutting_down = true;
            shared
                .controls
                .iter()
                .map(|(id, tx)| (*id, tx.clone()))
                .collect()
        };
        for (_, tx) in &ids {
            let _ = tx.send(JobControl::Suspend);
        }
        tokio::time::sleep(Duration::from_millis(450)).await;
        let mut shared = self.lock();
        for job in shared.jobs.values_mut() {
            if job.status.is_active() || job.status == JobStatus::Waiting {
                job.status = JobStatus::Paused;
            }
            job.progress.speed = 0.0;
        }
        shared.running.clear();
        shared.controls.clear();
    }

    /// A snapshot suitable for writing to disk. Active jobs become `Paused` so
    /// the next launch can resume them instead of pretending they are running.
    pub fn persisted_jobs(&self) -> Vec<Job> {
        let shared = self.lock();
        shared
            .jobs
            .values()
            .cloned()
            .map(|mut job| {
                if job.status.is_active() || job.status == JobStatus::Waiting {
                    job.status = JobStatus::Paused;
                }
                job.progress.speed = 0.0;
                job
            })
            .collect()
    }

    /// Drop history entries beyond `limit`, keeping the newest ones.
    pub fn trim_history(&self, limit: usize) -> usize {
        let mut shared = self.lock();
        let mut finished: Vec<(u64, chrono::DateTime<Utc>)> = shared
            .jobs
            .values()
            .filter(|j| j.status.is_terminal())
            .map(|j| {
                (
                    j.id,
                    j.finished_at.unwrap_or(j.created_at),
                )
            })
            .collect();
        if finished.len() <= limit {
            return 0;
        }
        finished.sort_by_key(|(_, at)| *at);
        let excess = finished.len() - limit;
        let ids: Vec<u64> = finished.into_iter().take(excess).map(|(id, _)| id).collect();
        for id in &ids {
            shared.jobs.remove(id);
        }
        ids.len()
    }
}

// ---------------------------------------------------------------------------
// Workers
// ---------------------------------------------------------------------------

enum EngineLine {
    Stdout(String),
    Stderr(String),
}

async fn run_job(
    shared: Arc<Mutex<Shared>>,
    events: mpsc::UnboundedSender<ManagerEvent>,
    job: Job,
    installed: InstalledBackend,
    controls: mpsc::UnboundedReceiver<JobControl>,
) {
    match job.backend {
        BackendKind::Aria2c => run_aria2(shared, events, job, installed, controls).await,
        BackendKind::Hydra => run_hydra(shared, events, job, installed, controls).await,
    }
}

fn with_shared<F: FnOnce(&mut Shared)>(shared: &Arc<Mutex<Shared>>, f: F) {
    if let Ok(mut guard) = shared.lock() {
        f(&mut guard);
    }
}

fn finish(
    shared: &Arc<Mutex<Shared>>,
    events: &mpsc::UnboundedSender<ManagerEvent>,
    id: u64,
    status: JobStatus,
    error: Option<String>,
) {
    with_shared(shared, |s| {
        if let Some(job) = s.jobs.get_mut(&id) {
            job.status = status;
            job.error = error.clone();
            job.finished_at = Some(Utc::now());
            job.progress.speed = 0.0;
            if status == JobStatus::Completed {
                if let Some(total) = job.progress.total {
                    job.progress.downloaded = total;
                }
            }
        }
        s.running.remove(&id);
        s.controls.remove(&id);
    });
    let _ = events.send(ManagerEvent::JobFinished { id, status, error });
}

fn finish_paused(shared: &Arc<Mutex<Shared>>, id: u64) {
    with_shared(shared, |s| {
        if let Some(job) = s.jobs.get_mut(&id) {
            job.status = JobStatus::Paused;
            job.progress.speed = 0.0;
            job.progress.idle_sample();
        }
        s.running.remove(&id);
        s.controls.remove(&id);
    });
}

fn start_spec(job: &Job, installed: &InstalledBackend) -> Option<StartSpec> {
    let url = Url::parse(&job.url).ok()?;
    let file_exists = job.output.exists();
    let overwrite = job.overwrite && file_exists && job.attempt == 0;
    // A later attempt is resuming bytes this job wrote, not replacing the user's
    // unrelated file, so `-c`/`continue` is correct even after a confirmation.
    let resume = job.settings.resume && file_exists && (job.attempt > 0 || !overwrite);
    Some(StartSpec {
        binary: installed.path.clone(),
        url,
        directory: job.directory.clone(),
        filename: job.filename.clone(),
        settings: job.settings.clone(),
        checksum: job.checksum.clone(),
        resume,
        overwrite,
    })
}

fn prepare(shared: &Arc<Mutex<Shared>>, id: u64, job: &mut Job, note: String) {
    with_shared(shared, |s| {
        if let Some(j) = s.jobs.get_mut(&id) {
            j.status = JobStatus::Connecting;
            j.attempt = j.attempt.saturating_add(1);
            j.finished_at = None;
            j.error = None;
            j.progress.begin(true);
            j.push_log(note);
            *job = j.clone();
        }
    });
}

fn record_sample(shared: &Arc<Mutex<Shared>>, id: u64, sample: ProgressSample) {
    with_shared(shared, |s| {
        if let Some(job) = s.jobs.get_mut(&id) {
            let total = sample.total.or(job.progress.total);
            job.progress.observe(sample.downloaded, total, sample.speed);
            if let Some(connections) = sample.connections {
                job.progress.connections = connections;
            }
            if job.status == JobStatus::Connecting {
                job.status = JobStatus::Downloading;
            }
        }
    });
}

fn log_line(shared: &Arc<Mutex<Shared>>, id: u64, line: impl Into<String>) {
    with_shared(shared, |s| {
        if let Some(job) = s.jobs.get_mut(&id) {
            job.push_log(line);
        }
    });
}

fn log_tail(shared: &Arc<Mutex<Shared>>, id: u64, fallback: &str) -> String {
    let shared = shared.lock().unwrap_or_else(|e| e.into_inner());
    shared
        .jobs
        .get(&id)
        .and_then(|j| {
            let lines: Vec<&str> = j
                .engine_log
                .iter()
                .rev()
                .take(2)
                .map(|s| s.as_str())
                .collect();
            if lines.is_empty() {
                None
            } else {
                Some(lines.into_iter().rev().collect::<Vec<_>>().join(" · "))
            }
        })
        .unwrap_or_else(|| fallback.to_string())
}

// ---------------------------------------------------------------------------
// aria2 worker
// ---------------------------------------------------------------------------

async fn run_aria2(
    shared: Arc<Mutex<Shared>>,
    events: mpsc::UnboundedSender<ManagerEvent>,
    mut job: Job,
    installed: InstalledBackend,
    mut controls: mpsc::UnboundedReceiver<JobControl>,
) {
    let id = job.id;
    let spec = match start_spec(&job, &installed) {
        Some(spec) => spec,
        None => {
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some("invalid URL for an aria2 job".into()),
            );
            return;
        }
    };

    let launch = match backend::plan_for(BackendKind::Aria2c, &spec) {
        Ok(LaunchPlan::Aria2Rpc {
            daemon,
            port,
            secret,
            options,
        }) => (daemon, port, secret, options),
        Ok(_) => {
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some("aria2 adapter returned a non-RPC plan".into()),
            );
            return;
        }
        Err(err) => {
            finish(&shared, &events, id, JobStatus::Failed, Some(err.to_string()));
            return;
        }
    };
    let (daemon, port, secret, options) = launch;

    prepare(
        &shared,
        id,
        &mut job,
        format!("starting aria2 RPC on 127.0.0.1:{port}"),
    );

    let mut child = match daemon.command().spawn() {
        Ok(child) => child,
        Err(err) => {
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some(format!("could not start aria2c: {err}")),
            );
            return;
        }
    };

    let rpc = Aria2Rpc::new(port, &secret);
    if let Err(err) = rpc.wait_ready(Duration::from_secs(12)).await {
        crate::backend::process::terminate(&mut child, Duration::from_secs(1)).await;
        finish(
            &shared,
            &events,
            id,
            JobStatus::Failed,
            Some(format!("aria2 RPC did not become ready: {err}")),
        );
        return;
    }

    let gid = match rpc.add_uri(&options, &job.url).await {
        Ok(gid) => gid,
        Err(err) => {
            let _ = rpc.shutdown().await;
            crate::backend::process::terminate(&mut child, Duration::from_secs(1)).await;
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some(format!("aria2 rejected the download: {err}")),
            );
            return;
        }
    };
    log_line(&shared, id, format!("aria2 gid {gid}"));

    let mut ticker = tokio::time::interval(Duration::from_millis(350));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut outcome: Option<(JobStatus, Option<String>)> = None;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                match rpc.tell_status(&gid).await {
                    Ok(status) => {
                        let sample = ProgressSample {
                            downloaded: status.downloaded(),
                            total: status.total(),
                            speed: Some(status.speed()),
                            connections: Some(status.connection_count()),
                        };
                        record_sample(&shared, id, sample);
                        if status.is_complete() {
                            outcome = Some((JobStatus::Completed, None));
                            break;
                        }
                        if status.is_error() {
                            let reason = status
                                .error_summary()
                                .unwrap_or_else(|| "aria2 reported an error".to_string());
                            outcome = Some((JobStatus::Failed, Some(reason)));
                            break;
                        }
                        if status.is_removed() {
                            outcome = Some((JobStatus::Cancelled, None));
                            break;
                        }
                        let paused = status.is_paused();
                        with_shared(&shared, |s| {
                            if let Some(job) = s.jobs.get_mut(&id) {
                                if paused {
                                    job.status = JobStatus::Paused;
                                } else if job.status == JobStatus::Paused
                                    || job.status == JobStatus::Connecting
                                {
                                    job.status = JobStatus::Downloading;
                                }
                            }
                        });
                        if paused {
                            with_shared(&shared, |s| {
                                if let Some(job) = s.jobs.get_mut(&id) {
                                    job.progress.idle_sample();
                                }
                            });
                        }
                    }
                    Err(err) => {
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                outcome = Some((
                                    JobStatus::Failed,
                                    Some(format!("aria2c exited unexpectedly ({status}): {err}")),
                                ));
                                break;
                            }
                            Ok(None) => {
                                log_line(&shared, id, format!("RPC retry: {err}"));
                            }
                            Err(io_err) => {
                                outcome = Some((
                                    JobStatus::Failed,
                                    Some(format!("aria2c process error: {io_err}")),
                                ));
                                break;
                            }
                        }
                    }
                }
            }
            control = controls.recv() => {
                match control {
                    Some(JobControl::Pause) => {
                        match rpc.pause(&gid).await {
                            Ok(()) => {
                                with_shared(&shared, |s| {
                                    if let Some(job) = s.jobs.get_mut(&id) {
                                        job.status = JobStatus::Paused;
                                        job.progress.idle_sample();
                                    }
                                });
                            }
                            Err(err) => log_line(&shared, id, format!("pause failed: {err}")),
                        }
                    }
                    Some(JobControl::Resume) => {
                        match rpc.unpause(&gid).await {
                            Ok(()) => {
                                with_shared(&shared, |s| {
                                    if let Some(job) = s.jobs.get_mut(&id) {
                                        job.status = JobStatus::Downloading;
                                    }
                                });
                            }
                            Err(err) => log_line(&shared, id, format!("resume failed: {err}")),
                        }
                    }
                    Some(JobControl::Cancel) => {
                        let _ = rpc.remove(&gid).await;
                        outcome = Some((JobStatus::Cancelled, None));
                        break;
                    }
                    Some(JobControl::Suspend) => {
                        let _ = rpc.pause(&gid).await;
                        outcome = Some((JobStatus::Paused, None));
                        break;
                    }
                    None => break,
                }
            }
        }
    }

    let _ = rpc.shutdown().await;
    crate::backend::process::terminate(&mut child, Duration::from_secs(2)).await;

    match outcome {
        Some((JobStatus::Paused, _)) => finish_paused(&shared, id),
        Some((status, error)) => finish(&shared, &events, id, status, error),
        None => finish(
            &shared,
            &events,
            id,
            JobStatus::Failed,
            Some("aria2 worker stopped without a result".into()),
        ),
    }
}

// ---------------------------------------------------------------------------
// Hydra worker
// ---------------------------------------------------------------------------

async fn run_hydra(
    shared: Arc<Mutex<Shared>>,
    events: mpsc::UnboundedSender<ManagerEvent>,
    mut job: Job,
    installed: InstalledBackend,
    mut controls: mpsc::UnboundedReceiver<JobControl>,
) {
    let id = job.id;
    let spec = match start_spec(&job, &installed) {
        Some(spec) => spec,
        None => {
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some("invalid URL for a Hydra job".into()),
            );
            return;
        }
    };

    let plan = match backend::plan_for(BackendKind::Hydra, &spec) {
        Ok(LaunchPlan::Process(plan)) => plan,
        Ok(_) => {
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some("Hydra adapter returned a non-process plan".into()),
            );
            return;
        }
        Err(err) => {
            finish(&shared, &events, id, JobStatus::Failed, Some(err.to_string()));
            return;
        }
    };

    prepare(&shared, id, &mut job, plan.display());

    let mut child = match plan.command().spawn() {
        Ok(child) => child,
        Err(err) => {
            finish(
                &shared,
                &events,
                id,
                JobStatus::Failed,
                Some(format!("could not start Hydra: {err}")),
            );
            return;
        }
    };

    let (line_tx, mut line_rx) = mpsc::unbounded_channel::<EngineLine>();
    if let Some(stdout) = child.stdout.take() {
        let tx = line_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(EngineLine::Stdout(line)).is_err() {
                    break;
                }
            }
        });
    }
    if let Some(stderr) = child.stderr.take() {
        let tx = line_tx.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(stderr).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if tx.send(EngineLine::Stderr(line)).is_err() {
                    break;
                }
            }
        });
    }
    drop(line_tx);

    let mut ticker = tokio::time::interval(Duration::from_millis(250));
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut exit: Option<std::process::ExitStatus> = None;
    let mut saw_progress = false;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        exit = Some(status);
                        break;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        finish(
                            &shared,
                            &events,
                            id,
                            JobStatus::Failed,
                            Some(format!("could not poll Hydra process: {err}")),
                        );
                        return;
                    }
                }
            }
            line = line_rx.recv() => {
                let Some(line) = line else { continue };
                match line {
                    EngineLine::Stdout(text) => {
                        if let Some(sample) = crate::backend::hydra::parse_progress_line(&text) {
                            saw_progress = true;
                            record_sample(&shared, id, sample);
                        } else if crate::backend::hydra::HydraBackend::is_meaningful_line(&text) {
                            log_line(&shared, id, text);
                        }
                    }
                    EngineLine::Stderr(text) => {
                        if crate::backend::hydra::HydraBackend::is_meaningful_line(&text) {
                            log_line(&shared, id, text);
                        } else if let Some(sample) = crate::backend::hydra::parse_progress_line(&text) {
                            saw_progress = true;
                            record_sample(&shared, id, sample);
                        }
                    }
                }
            }
            control = controls.recv() => {
                match control {
                    Some(JobControl::Pause) | Some(JobControl::Suspend) => {
                        crate::backend::process::terminate(&mut child, Duration::from_secs(2)).await;
                        finish_paused(&shared, id);
                        return;
                    }
                    Some(JobControl::Cancel) => {
                        crate::backend::process::terminate(&mut child, Duration::from_secs(2)).await;
                        finish(
                            &shared,
                            &events,
                            id,
                            JobStatus::Cancelled,
                            Some("cancelled; a partial file may remain".into()),
                        );
                        return;
                    }
                    Some(JobControl::Resume) => {
                        // Resume while running is a no-op; resuming a paused job
                        // re-enters the queue and restarts with `-c`.
                    }
                    None => break,
                }
            }
        }
    }

    let status = match exit {
        Some(status) => status,
        None => match child.wait().await {
            Ok(status) => status,
            Err(err) => {
                finish(
                    &shared,
                    &events,
                    id,
                    JobStatus::Failed,
                    Some(format!("Hydra process disappeared: {err}")),
                );
                return;
            }
        },
    };

    if status.success() {
        if job.settings.verify {
            with_shared(&shared, |s| {
                if let Some(j) = s.jobs.get_mut(&id) {
                    j.status = JobStatus::Verifying;
                }
            });
        }
        // Trust the file on disk for the final size, when it exists.
        if let Ok(meta) = std::fs::metadata(&job.output) {
            let sample = ProgressSample {
                downloaded: meta.len(),
                total: job.progress.total.or(Some(meta.len())),
                speed: Some(0.0),
                connections: Some(job.settings.connections as u32),
            };
            record_sample(&shared, id, sample);
        }
        log_line(&shared, id, "hydra finished successfully");
        finish(&shared, &events, id, JobStatus::Completed, None);
    } else {
        let tail = log_tail(
            &shared,
            id,
            &crate::backend::hydra::exit_label(status.code()),
        );
        let reason = if saw_progress {
            format!("Hydra stopped: {tail}")
        } else {
            format!("Hydra failed before transferring data: {tail}")
        };
        log_line(&shared, id, reason.clone());
        finish(&shared, &events, id, JobStatus::Failed, Some(reason));
    }
}
