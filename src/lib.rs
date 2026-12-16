//! KIRIN — a single-window terminal download manager for aria2c and Hydra.
//!
//! The crate is split into a reusable library plus a thin binary so the queue,
//! presets, parsers and configuration can be tested without a terminal.

pub mod app;
pub mod backend;
pub mod config;
pub mod download;
pub mod events;
pub mod logging;
pub mod state;
pub mod ui;
pub mod utils;
