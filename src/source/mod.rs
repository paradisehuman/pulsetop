//! Where the numbers come from: one collector per platform.

use crate::model::RawSample;
use std::io;

pub mod demo;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "linux", test))]
mod linux_parse;
#[cfg(target_os = "macos")]
mod macos;
mod users;

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
compile_error!("pulsetop supports macOS and Linux");

/// Reads raw counters. No arithmetic beyond unit conversion happens here.
pub trait Source: Send {
    fn sample(&mut self) -> io::Result<RawSample>;
}

/// The collector for the system this was built for.
pub fn native() -> io::Result<Box<dyn Source>> {
    #[cfg(target_os = "linux")]
    return Ok(Box::new(linux::Linux::new()?));
    #[cfg(target_os = "macos")]
    return Ok(Box::new(macos::MacOs::new()?));
}

/// When `pid` started, in the unit of [`crate::model::RawProc::start`].
/// `None` if it is gone or may not be inspected.
pub fn start_time(pid: i32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    return linux::start_time(pid);
    #[cfg(target_os = "macos")]
    return macos::start_time(pid);
}

fn load_average() -> [f64; 3] {
    let mut load = [0.0; 3];
    // SAFETY: the array has room for the three values asked for.
    unsafe { libc::getloadavg(load.as_mut_ptr(), 3) };
    load
}
