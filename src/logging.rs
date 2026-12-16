//! Log capture for the Logs overlay and an append-only file sink.
//!
//! The TUI owns the terminal, so human output cannot go to stderr. Every
//! `tracing` event is captured into a bounded in-memory ring buffer and mirrored
//! to `~/.local/state/kirin/kirin.log`.

use std::collections::VecDeque;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};

use chrono::Local;
use tracing::field::{Field, Visit};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::fmt::writer::MakeWriter;
use tracing_subscriber::layer::{Context, Layer};
use tracing_subscriber::prelude::*;

/// A log file shared between every writer `tracing` may create.
#[derive(Clone)]
struct SharedFile(Arc<Mutex<std::fs::File>>);

struct FileGuard<'a>(std::sync::MutexGuard<'a, std::fs::File>);

impl std::io::Write for FileGuard<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl<'a> MakeWriter<'a> for SharedFile {
    type Writer = FileGuard<'a>;

    fn make_writer(&'a self) -> Self::Writer {
        FileGuard(self.0.lock().unwrap_or_else(|err| err.into_inner()))
    }
}

#[derive(Debug, Clone)]
pub struct LogEntry {
    pub time: String,
    pub level: Level,
    pub target: String,
    pub message: String,
}

impl LogEntry {
    pub fn level_label(&self) -> &'static str {
        match self.level {
            Level::ERROR => "ERROR",
            Level::WARN => "WARN",
            Level::INFO => "INFO",
            Level::DEBUG => "DEBUG",
            Level::TRACE => "TRACE",
        }
    }
}

type Buffer = Arc<Mutex<VecDeque<LogEntry>>>;

fn global() -> &'static Buffer {
    static BUFFER: OnceLock<Buffer> = OnceLock::new();
    BUFFER.get_or_init(|| Arc::new(Mutex::new(VecDeque::with_capacity(512))))
}

/// Handle passed to the UI.
#[derive(Debug, Clone)]
pub struct LogBuffer {
    inner: Buffer,
    capacity: usize,
}

impl LogBuffer {
    pub fn entries(&self) -> Vec<LogEntry> {
        self.inner
            .lock()
            .map(|b| b.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map(|b| b.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn push(&self, level: Level, target: &str, message: impl Into<String>) {
        push_entry(
            &self.inner,
            self.capacity,
            LogEntry {
                time: Local::now().format("%H:%M:%S").to_string(),
                level,
                target: target.to_string(),
                message: message.into(),
            },
        );
    }

    pub fn info(&self, message: impl Into<String>) {
        self.push(Level::INFO, "kirin", message);
    }

    pub fn warn(&self, message: impl Into<String>) {
        self.push(Level::WARN, "kirin", message);
    }

    pub fn error(&self, message: impl Into<String>) {
        self.push(Level::ERROR, "kirin", message);
    }
}

fn push_entry(buffer: &Buffer, capacity: usize, entry: LogEntry) {
    if let Ok(mut b) = buffer.lock() {
        b.push_back(entry);
        while b.len() > capacity {
            b.pop_front();
        }
    }
}

struct CaptureLayer {
    capacity: usize,
}

#[derive(Default)]
struct FieldVisitor {
    message: String,
    extras: Vec<String>,
}

impl Visit for FieldVisitor {
    fn record_str(&mut self, field: &Field, value: &str) {
        if field.name() == "message" {
            self.message = value.to_string();
        } else {
            self.extras.push(format!("{}={value}", field.name()));
        }
    }

    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let rendered = format!("{value:?}");
        if field.name() == "message" {
            if self.message.is_empty() {
                self.message = rendered.trim_matches('"').to_string();
            } else {
                self.message.push(' ');
                self.message.push_str(rendered.trim_matches('"'));
            }
        } else {
            self.extras.push(format!("{}={rendered}", field.name()));
        }
    }
}

impl<S: Subscriber> Layer<S> for CaptureLayer {
    fn on_event(&self, event: &Event<'_>, _ctx: Context<'_, S>) {
        let mut visitor = FieldVisitor::default();
        event.record(&mut visitor);
        if visitor.message.is_empty() {
            visitor.message = visitor.extras.join(" ");
        }
        let message = if visitor.extras.is_empty() {
            visitor.message
        } else {
            format!("{} ({})", visitor.message, visitor.extras.join(", "))
        };
        push_entry(
            global(),
            self.capacity,
            LogEntry {
                time: Local::now().format("%H:%M:%S").to_string(),
                level: *event.metadata().level(),
                target: event.metadata().target().to_string(),
                message,
            },
        );
    }
}

/// Install the tracing subscriber and return the UI's log handle.
pub fn init(capacity: usize, log_file: Option<PathBuf>) -> LogBuffer {
    let buffer = global().clone();
    // Keep the buffer bounded even before the layer is installed.
    if let Ok(mut b) = buffer.lock() {
        b.clear();
    }

    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new("kirin=info,kirin::download=info,kirin::backend=info")
    });

    let capture = CaptureLayer { capacity };

    if let Some(path) = log_file {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
        {
            Ok(file) => {
                let file = SharedFile(Arc::new(Mutex::new(file)));
                let subscriber = tracing_subscriber::registry()
                    .with(filter)
                    .with(capture)
                    .with(
                        tracing_subscriber::fmt::layer()
                            .with_writer(file)
                            .with_ansi(false)
                            .with_target(true),
                    );
                let _ = tracing::subscriber::set_global_default(subscriber);
            }
            Err(err) => {
                let subscriber = tracing_subscriber::registry().with(filter).with(capture);
                let _ = tracing::subscriber::set_global_default(subscriber);
                tracing::warn!(path = %path.display(), %err, "cannot open log file");
            }
        }
    } else {
        let subscriber = tracing_subscriber::registry().with(filter).with(capture);
        let _ = tracing::subscriber::set_global_default(subscriber);
    }

    LogBuffer {
        inner: buffer,
        capacity,
    }
}

/// Path of the append-only engine log.
pub fn log_path() -> PathBuf {
    crate::utils::filesystem::log_dir().join("kirin.log")
}
