//! Where the numbers come from: one collector per platform.

use crate::model::RawSample;
use std::io;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "linux", test))]
mod linux_parse;
#[cfg(any(target_os = "linux", test))]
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
    return Err(io::Error::from(io::ErrorKind::Unsupported));
}

/// When `pid` started, in the unit of [`crate::model::RawProc::start`].
/// `None` if it is gone or may not be inspected.
#[cfg_attr(target_os = "macos", allow(unused_variables))]
pub fn start_time(pid: i32) -> Option<u64> {
    #[cfg(target_os = "linux")]
    return linux::start_time(pid);
    #[cfg(target_os = "macos")]
    return None;
}

#[cfg(target_os = "linux")]
fn load_average() -> [f64; 3] {
    let mut load = [0.0; 3];
    // SAFETY: the array has room for the three values asked for.
    unsafe { libc::getloadavg(load.as_mut_ptr(), 3) };
    load
}
