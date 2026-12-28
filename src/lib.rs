//! pulsetop: a terminal system monitor with its own macOS and Linux collectors.
//!
//! Data flows one way: a [`source::Source`] reads counters, [`rates`] turns two
//! readings into a [`model::Snapshot`], [`sampler`] does both on a thread, and
//! [`ui`] draws what [`app`] holds.

pub mod app;
pub mod cli;
pub mod format;
pub mod model;
pub mod process;
pub mod rates;
pub mod sampler;
pub mod source;
pub mod ui;
