//! The two shapes data takes: raw counters from the system, and the snapshot
//! of rates that gets drawn.

use std::sync::Arc;
use std::time::{Duration, Instant};

/// Cumulative scheduler time of one core, in whatever unit the system uses.
#[derive(Clone, Debug, PartialEq)]
pub struct CoreTicks {
    pub id: u32,
    pub busy: u64,
    pub total: u64,
}

/// Cumulative bytes moved by one disk or network interface.
/// For a network interface, `read` is received and `written` is sent.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub read: u64,
    pub written: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Memory {
    pub total: u64,
    pub used: u64,
    pub swap_total: u64,
    pub swap_used: u64,
}

/// One process. `None` means the system would not let us read the value.
#[derive(Clone, Debug, PartialEq)]
pub struct RawProc {
    pub pid: i32,
    /// Start time in a platform-specific unit. With `pid`, identifies a process.
    pub start: u64,
    pub user: Arc<str>,
    pub name: Arc<str>,
    pub cpu_ns: Option<u64>,
    pub mem: Option<u64>,
}

/// Everything a [`crate::source::Source`] reads in one go. Counters only: no
/// rates, no percentages.
#[derive(Clone, Debug)]
pub struct RawSample {
    pub at: Instant,
    pub cores: Vec<CoreTicks>,
    pub mem: Memory,
    pub net: Vec<Device>,
    pub disk: Vec<Device>,
    pub load: [f64; 3],
    pub uptime: Duration,
    pub procs: Vec<RawProc>,
}

/// Bytes per second.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IoRate {
    pub read: f64,
    pub written: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProcRow {
    pub pid: i32,
    pub start: u64,
    pub user: Arc<str>,
    pub name: Arc<str>,
    /// Percentage of one core, so a process with two busy threads reads 200.
    pub cpu: Option<f64>,
    pub mem: Option<u64>,
}

/// What gets drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Average over all cores, 0 to 100.
    pub cpu: f64,
    /// Per core, 0 to 100.
    pub cores: Vec<f64>,
    pub mem: Memory,
    pub net: IoRate,
    pub disk: IoRate,
    pub load: [f64; 3],
    pub uptime: Duration,
    pub procs: Vec<ProcRow>,
}
