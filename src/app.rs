//! Application entry point and the input/tick/event loop.
//!
//! The loop is intentionally small: render the dashboard, wait for a key, a
//! tick, a worker event or SIGTERM, then repeat. Workers never block the UI.

use std::time::Duration;

use anyhow::Result;
use crossterm::event::{Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use futures::StreamExt;
use tokio::signal::unix::{signal, SignalKind};
use tokio::time::{interval, MissedTickBehavior};

use crate::backend::{detect_all, BackendKind};
use crate::config::Config;
use crate::download::presets::PresetKind;
use crate::logging;
use crate::state::{
    self, AddDraft, App, CustomField, Focus, JobAction, Popup, ToastLevel,
};
use crate::ui;
use crate::ui::components::TextInput;
use crate::utils::filesystem;

pub async fn run() -> Result<()> {
    let config = Config::load();
    let logs = logging::init(config.ui.max_log_lines, Some(logging::log_path()));
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        backend = config.backend.id(),
        "KIRIN starting"
    );

    let persisted = state::load_state();
    let backend_statuses = detect_all(
        config.backends.aria2c.as_deref(),
        config.backends.hydra.as_deref(),
    )
    .await;
    for status in &backend_statuses {
        match status.installed() {
            Some(installed) => tracing::info!(
                backend = installed.kind.id(),
                path = %installed.path.display(),
                version = %installed.version,
                "backend ready"
            ),
            None => tracing::warn!(
                backend = status.kind().id(),
                reason = %status.hint(),
                "backend unavailable"
            ),
        }
    }

    let mut app = App::new(config, backend_statuses, logs.clone(), persisted);
    app.manager.set_backends(app.installed_backends());
    if !app.backend_ready(app.backend) {
        logs.warn(format!(
            "{} is selected but not installed; choose an engine with [B]",
            app.backend.name()
        ));
    }
    if let Some(job) = app.manager.jobs().first() {
        tracing::info!(jobs = app.manager.len(), first = %job.filename, "queue restored");
    }

    let mut terminal = ratatui::init();
    let result = event_loop(&mut terminal, &mut app).await;

    // Stop engines and persist before restoring the terminal so nothing is
    // printed over the UI.
    app.manager.shutdown().await;
    app.save_final();
    ratatui::restore();

    match result {
        Ok(()) => Ok(()),
        Err(err) => {
            tracing::error!(%err, "fatal error");
            Err(err)
        }
    }
}

async fn event_loop(terminal: &mut ratatui::DefaultTerminal, app: &mut App) -> Result<()> {
    let mut ticker = interval(Duration::from_millis(app.config.ui.refresh_rate_ms));
    ticker.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut keys = EventStream::new();
    let mut sigterm = signal(SignalKind::terminate()).ok();

    loop {
        app.tick();
        app.manager.set_max_concurrent(app.config.download.max_concurrent);
        app.manager.pump().await;

        terminal.draw(|frame| ui::render(frame, app))?;

        if app.should_quit {
            break;
        }

        tokio::select! {
            _ = ticker.tick() => {}
            next = keys.next() => {
                if let Some(Ok(event)) = next {
                    match event {
                        Event::Key(key) if key.kind == KeyEventKind::Press => app.handle_key(key),
                        Event::Resize(_, _) => {}
                        _ => {}
                    }
                }
            }
            Some(event) = app.manager_rx.recv() => {
                app.handle_manager_event(event);
            }
            Some(event) = app.app_rx.recv() => {
                app.handle_app_event(event);
            }
            _ = async {
                match &mut sigterm {
                    Some(signal) => { signal.recv().await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                tracing::warn!("SIGTERM received, shutting down");
                app.request_quit();
                if app.popup.is_some() {
                    app.should_quit = true;
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Keyboard handling
// ---------------------------------------------------------------------------

impl App {
    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('c') => {
                    self.request_quit();
                    return;
                }
                KeyCode::Char('u') if self.popup.is_none() && self.focus == Focus::Url => {
                    self.url_input.clear();
                    return;
                }
                _ => {}
            }
        }

        if let Some(popup) = self.popup.clone() {
            self.handle_popup_key(key, popup);
            return;
        }

        // Global shortcuts that are safe while the URL field is focused.
        match key.code {
            KeyCode::Tab | KeyCode::BackTab => {
                self.focus = match self.focus {
                    Focus::Url => Focus::Queue,
                    Focus::Queue => Focus::Url,
                };
                return;
            }
            KeyCode::Esc => {
                if self.focus == Focus::Url {
                    self.focus = Focus::Queue;
                }
                return;
            }
            _ => {}
        }

        if self.focus == Focus::Url {
            match key.code {
                KeyCode::Enter => self.submit_url(),
                KeyCode::Up => {
                    self.focus = Focus::Queue;
                    self.move_selection(-1);
                }
                KeyCode::Down => {
                    self.focus = Focus::Queue;
                    self.move_selection(1);
                }
                _ => {
                    self.url_input.handle_key(&key);
                }
            }
            return;
        }

        match key.code {
            KeyCode::Up => self.move_selection(-1),
            KeyCode::Down => self.move_selection(1),
            KeyCode::PageUp => self.move_selection(-5),
            KeyCode::PageDown => self.move_selection(5),
            KeyCode::Enter => self.open_job_menu(),
            KeyCode::Char(c) => match c.to_ascii_lowercase() {
                'n' => self.focus = Focus::Url,
                'b' => self.open_backend_picker(),
                'p' => self.open_preset_picker(),
                'd' => self.open_directory_popup(),
                'y' => self.open_custom_popup(),
                'l' => self.open_logs(),
                'h' | '?' => self.open_help(),
                'q' => self.request_quit(),
                ' ' => self.toggle_pause_selected(),
                'c' => self.request_cancel_selected(),
                'r' => self.retry_selected(),
                'x' => self.request_remove_selected(),
                'f' => self.clear_finished(),
                _ => {}
            },
            KeyCode::Delete | KeyCode::Backspace => self.request_remove_selected(),
            _ => {}
        }
    }

    fn handle_popup_key(&mut self, key: KeyEvent, popup: Popup) {
        self.popup = None;
        let mut restore: Option<Popup> = None;

        match popup {
            Popup::Backend { mut index } => {
                let count = BackendKind::ALL.len();
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Up | KeyCode::Char('k') => index = index.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        index = (index + 1).min(count.saturating_sub(1))
                    }
                    KeyCode::Char(c) if c.is_ascii_digit() => {
                        let n = c.to_digit(10).unwrap_or(1) as usize;
                        if n >= 1 && n <= count {
                            index = n - 1;
                        }
                    }
                    KeyCode::Enter | KeyCode::Tab => {
                        if let Some(kind) = BackendKind::ALL.get(index) {
                            self.apply_backend(*kind);
                        }
                        return;
                    }
                    _ => {}
                }
                restore = Some(Popup::Backend { index });
            }
            Popup::Preset { mut index } => {
                let count = PresetKind::ALL.len();
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Up | KeyCode::Char('k') => index = index.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        index = (index + 1).min(count.saturating_sub(1))
                    }
                    KeyCode::Char(c) if c.is_ascii_digit() => {
                        let n = c.to_digit(10).unwrap_or(1) as usize;
                        if n >= 1 && n <= count {
                            index = n - 1;
                        }
                    }
                    KeyCode::Enter | KeyCode::Tab => {
                        if let Some(preset) = PresetKind::ALL.get(index) {
                            self.apply_preset(*preset);
                        }
                        return;
                    }
                    _ => {}
                }
                restore = Some(Popup::Preset { index });
            }
            Popup::Directory { mut input } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Enter => match self.set_directory(input.value()) {
                    Ok(()) => return,
                    Err(err) => {
                        self.notify(ToastLevel::Warning, err);
                        restore = Some(Popup::Directory { input });
                    }
                },
                _ => {
                    input.handle_key(&key);
                    restore = Some(Popup::Directory { input });
                }
            },
            Popup::Add(mut draft) => match key.code {
                KeyCode::Esc => return,
                KeyCode::Tab | KeyCode::Down => {
                    draft.field_next();
                    restore = Some(Popup::Add(draft));
                }
                KeyCode::Up => {
                    draft.field_next();
                    restore = Some(Popup::Add(draft));
                }
                KeyCode::Left => {
                    match draft.field {
                        crate::state::AddField::Backend => draft.cycle_backend(false),
                        crate::state::AddField::Preset => draft.cycle_preset(false),
                        _ => {
                            draft.filename.handle_key(&key);
                        }
                    }
                    restore = Some(Popup::Add(draft));
                }
                KeyCode::Right => {
                    match draft.field {
                        crate::state::AddField::Backend => draft.cycle_backend(true),
                        crate::state::AddField::Preset => draft.cycle_preset(true),
                        _ => {
                            draft.filename.handle_key(&key);
                        }
                    }
                    restore = Some(Popup::Add(draft));
                }
                KeyCode::Enter => {
                    self.commit_add(draft);
                    return;
                }
                _ => {
                    if draft.field == crate::state::AddField::Filename {
                        draft.filename.handle_key(&key);
                    }
                    restore = Some(Popup::Add(draft));
                }
            },
            Popup::Confirm {
                title,
                message,
                action,
                mut yes,
            } => match key.code {
                KeyCode::Esc => return,
                KeyCode::Left
                | KeyCode::Right
                | KeyCode::Tab
                | KeyCode::Char('y')
                | KeyCode::Char('n') => {
                    if matches!(key.code, KeyCode::Char('y')) {
                        self.confirm(action);
                        return;
                    }
                    if matches!(key.code, KeyCode::Char('n')) {
                        return;
                    }
                    yes = !yes;
                    restore = Some(Popup::Confirm {
                        title,
                        message,
                        action,
                        yes,
                    });
                }
                KeyCode::Enter => {
                    self.confirm(action);
                    return;
                }
                _ => {
                    restore = Some(Popup::Confirm {
                        title,
                        message,
                        action,
                        yes,
                    });
                }
            },
            Popup::JobMenu { mut index } => {
                let count = JobAction::ALL.len();
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Up | KeyCode::Char('k') => index = index.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        index = (index + 1).min(count.saturating_sub(1))
                    }
                    KeyCode::Enter => {
                        let action = JobAction::ALL[index];
                        self.execute_job_action(action);
                        return;
                    }
                    _ => {}
                }
                restore = Some(Popup::JobMenu { index });
            }
            Popup::Custom { mut index } => {
                let count = CustomField::ALL.len();
                match key.code {
                    KeyCode::Esc => return,
                    KeyCode::Up | KeyCode::Char('k') => index = index.saturating_sub(1),
                    KeyCode::Down | KeyCode::Char('j') => {
                        index = (index + 1).min(count.saturating_sub(1))
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        CustomField::ALL[index].adjust(&mut self.custom, false)
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        CustomField::ALL[index].adjust(&mut self.custom, true)
                    }
                    KeyCode::Enter => {
                        let field = CustomField::ALL[index];
                        if field.is_toggle() {
                            field.toggle(&mut self.custom);
                        } else {
                            field.adjust(&mut self.custom, true);
                        }
                        self.custom.sanitize();
                        self.config.presets.custom = self.custom;
                        self.dirty = true;
                    }
                    _ => {}
                }
                restore = Some(Popup::Custom { index });
            }
            Popup::Help { mut scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return,
                KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                KeyCode::PageDown => scroll = scroll.saturating_add(10),
                KeyCode::PageUp => scroll = scroll.saturating_sub(10),
                _ => {}
            },
            Popup::Logs { mut scroll } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => return,
                KeyCode::Down | KeyCode::Char('j') => scroll = scroll.saturating_add(1),
                KeyCode::Up | KeyCode::Char('k') => scroll = scroll.saturating_sub(1),
                KeyCode::PageDown => scroll = scroll.saturating_add(10),
                KeyCode::PageUp => scroll = scroll.saturating_sub(10),
                KeyCode::Char('g') => scroll = 0,
                _ => {}
            },
            Popup::Error { .. } => match key.code {
                KeyCode::Enter | KeyCode::Esc => return,
                _ => {
                    self.popup = None;
                    return;
                }
            },
        }

        self.popup = restore;
    }

    fn open_backend_picker(&mut self) {
        let index = BackendKind::ALL
            .iter()
            .position(|k| *k == self.backend)
            .unwrap_or(0);
        self.popup = Some(Popup::Backend { index });
    }

    fn open_preset_picker(&mut self) {
        let index = PresetKind::ALL
            .iter()
            .position(|p| *p == self.preset)
            .unwrap_or(0);
        self.popup = Some(Popup::Preset { index });
    }

    fn open_directory_popup(&mut self) {
        let input = TextInput::with_value(filesystem::contract_tilde(
            &self.config.resolved_directory(),
        ));
        self.popup = Some(Popup::Directory { input });
    }

    fn open_custom_popup(&mut self) {
        self.popup = Some(Popup::Custom { index: 0 });
    }

    fn open_logs(&mut self) {
        self.popup = Some(Popup::Logs { scroll: 0 });
    }

    fn open_help(&mut self) {
        self.popup = Some(Popup::Help { scroll: 0 });
    }

    fn open_job_menu(&mut self) {
        if self.selected_job().is_none() {
            self.notify(ToastLevel::Warning, "no download selected");
            return;
        }
        self.popup = Some(Popup::JobMenu { index: 0 });
    }

    /// Add overlay metadata summary used by tests and the details panel.
    pub fn draft_summary(draft: &AddDraft) -> String {
        format!(
            "{} · {} · {}",
            draft.preset.label(),
            draft.backend.name(),
            draft
                .metadata
                .total
                .map(crate::utils::format::bytes)
                .unwrap_or_else(|| "unknown size".into())
        )
    }
}
