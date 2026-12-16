//! Progress is derived from engine measurements only.

use std::thread::sleep;
use std::time::Duration;

use kirin::download::progress::ProgressState;

#[test]
fn engine_reported_speed_is_used_verbatim() {
    let mut p = ProgressState::default();
    p.begin(false);
    p.observe(4_000_000, Some(8_000_000), Some(1_500_000.0));
    assert_eq!(p.speed, 1_500_000.0);
    assert_eq!(p.percent(), Some(50.0));
    assert_eq!(p.size_label(), "4.00 MB / 8.00 MB");
}

#[test]
fn missing_speed_is_derived_from_byte_delta() {
    let mut p = ProgressState::default();
    p.begin(false);
    p.observe(0, Some(10_000), None);
    sleep(Duration::from_millis(80));
    p.observe(80_000, Some(10_000), None);
    assert!(p.speed > 0.0, "derived speed should be positive");
}

#[test]
fn counters_never_move_backwards() {
    let mut p = ProgressState::default();
    p.begin(false);
    p.observe(5_000, Some(10_000), Some(1.0));
    p.observe(3_000, Some(10_000), Some(1.0));
    assert_eq!(p.downloaded, 5_000);
}

#[test]
fn total_can_arrive_after_the_first_sample() {
    let mut p = ProgressState::default();
    p.begin(false);
    p.observe(1_000, None, Some(1.0));
    assert!(p.percent().is_none());
    p.observe(1_000, Some(4_000), Some(1.0));
    assert_eq!(p.percent(), Some(25.0));
}

#[test]
fn idle_samples_drop_speed_but_keep_history() {
    let mut p = ProgressState::default();
    p.begin(false);
    p.observe(1_000, Some(2_000), Some(900.0));
    let history = p.samples.len();
    p.idle_sample();
    assert_eq!(p.speed, 0.0);
    assert!(p.samples.len() >= history);
    assert_eq!(p.samples.back().copied(), Some(0));
}

#[test]
fn reset_clears_everything_before_a_retry() {
    let mut p = ProgressState::default();
    p.begin(false);
    p.observe(1_000, Some(2_000), Some(12.0));
    p.reset();
    assert_eq!(p.downloaded, 0);
    assert_eq!(p.total, None);
    assert_eq!(p.speed, 0.0);
    assert!(p.samples.is_empty());
}

#[test]
fn resume_keeps_existing_bytes() {
    let mut p = ProgressState::default();
    p.downloaded = 2_048;
    p.total = Some(4_096);
    p.begin(true);
    assert_eq!(p.downloaded, 2_048);
    assert_eq!(p.percent(), Some(50.0));
}
