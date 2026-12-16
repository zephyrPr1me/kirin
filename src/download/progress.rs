//! Live progress state for one download.
//!
//! Everything here comes from engine measurements: aria2's RPC counters or
//! Hydra's own progress lines. Speeds are derived from consecutive byte counts
//! with a smoothed average; nothing is invented.

use std::collections::VecDeque;
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::utils::format;

const MAX_SAMPLES: usize = 120;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProgressState {
    pub downloaded: u64,
    pub total: Option<u64>,
    /// Instantaneous rate reported by the engine, bytes per second.
    pub speed: f64,
    pub avg_speed: f64,
    pub connections: u32,
    pub retries: u32,
    /// Recent rates for the speed graph.
    pub samples: VecDeque<u64>,

    #[serde(skip)]
    started: Option<Instant>,
    #[serde(skip)]
    baseline: u64,
    #[serde(skip)]
    last_sample: Option<Instant>,
    #[serde(skip)]
    last_bytes: u64,
}

impl ProgressState {
    /// Reset for a fresh attempt while keeping the total and byte count when the
    /// engine resumes a partial file.
    pub fn begin(&mut self, keep_downloaded: bool) {
        if !keep_downloaded {
            self.downloaded = 0;
        }
        self.baseline = self.downloaded;
        self.last_bytes = self.downloaded;
        self.speed = 0.0;
        self.avg_speed = 0.0;
        self.retries = 0;
        self.started = Some(Instant::now());
        self.last_sample = None;
        self.samples.clear();
    }

    /// Clear everything before a manual retry.
    pub fn reset(&mut self) {
        self.downloaded = 0;
        self.total = None;
        self.speed = 0.0;
        self.avg_speed = 0.0;
        self.connections = 0;
        self.retries = 0;
        self.samples.clear();
        self.started = None;
        self.baseline = 0;
        self.last_sample = None;
        self.last_bytes = 0;
    }

    /// Feed an engine measurement. `speed` may be `None` when the engine does not
    /// report a rate; it is then derived from the byte delta.
    pub fn observe(&mut self, downloaded: u64, total: Option<u64>, speed: Option<f64>) {
        let now = Instant::now();
        if total.is_some() {
            self.total = total;
        }
        if downloaded >= self.downloaded || downloaded == 0 {
            self.downloaded = downloaded.max(self.downloaded.min(downloaded));
        }
        let derived = match self.last_sample {
            Some(prev) => {
                let dt = now.duration_since(prev).as_secs_f64();
                if dt >= 0.05 && downloaded >= self.last_bytes {
                    (downloaded - self.last_bytes) as f64 / dt
                } else {
                    self.speed
                }
            }
            None => 0.0,
        };
        self.speed = speed.filter(|s| s.is_finite() && *s >= 0.0).unwrap_or(derived);
        self.last_sample = Some(now);
        self.last_bytes = downloaded;

        if let Some(started) = self.started {
            let elapsed = started.elapsed().as_secs_f64();
            let moved = downloaded.saturating_sub(self.baseline) as f64;
            self.avg_speed = if elapsed > 0.25 {
                moved / elapsed
            } else {
                self.speed
            };
        } else {
            self.avg_speed = self.speed;
        }

        self.samples.push_back(self.speed.round() as u64);
        while self.samples.len() > MAX_SAMPLES {
            self.samples.pop_front();
        }
    }

    /// Record a zero-rate sample while the job is paused or waiting.
    pub fn idle_sample(&mut self) {
        self.speed = 0.0;
        self.samples.push_back(0);
        while self.samples.len() > MAX_SAMPLES {
            self.samples.pop_front();
        }
    }

    pub fn percent(&self) -> Option<f64> {
        format::percent(self.downloaded, self.total)
    }

    pub fn eta(&self) -> Option<f64> {
        format::eta(self.downloaded, self.total, self.avg_speed)
    }

    pub fn percent_label(&self) -> String {
        match self.percent() {
            Some(p) => format!("{p:.1}%"),
            None => "—".to_string(),
        }
    }

    pub fn speed_label(&self) -> String {
        format::speed(self.speed)
    }

    pub fn avg_speed_label(&self) -> String {
        format::speed(self.avg_speed)
    }

    pub fn eta_label(&self) -> String {
        match self.eta() {
            Some(secs) => format::duration(secs),
            None => "--:--".to_string(),
        }
    }

    pub fn size_label(&self) -> String {
        match self.total {
            Some(total) => format!(
                "{} / {}",
                format::bytes(self.downloaded),
                format::bytes(total)
            ),
            None => format::bytes(self.downloaded),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_and_eta_need_a_total() {
        let mut p = ProgressState::default();
        p.begin(false);
        p.observe(50, None, Some(10.0));
        assert_eq!(p.percent(), None);
        assert!(p.eta().is_none());

        p.observe(50, Some(100), Some(10.0));
        assert_eq!(p.percent(), Some(50.0));
        assert!(p.eta().is_some());
    }

    #[test]
    fn samples_are_bounded() {
        let mut p = ProgressState::default();
        p.begin(false);
        for i in 0..500 {
            p.observe(i, Some(500), Some(1.0));
        }
        assert!(p.samples.len() <= MAX_SAMPLES);
    }

    #[test]
    fn resume_keeps_downloaded_bytes() {
        let mut p = ProgressState::default();
        p.downloaded = 1_000;
        p.begin(true);
        assert_eq!(p.downloaded, 1_000);
        p.begin(false);
        assert_eq!(p.downloaded, 0);
    }
}
