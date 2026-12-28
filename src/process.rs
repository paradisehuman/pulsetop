//! Ending a process, carefully.

use crate::source;
use std::fmt;
use std::io;

#[derive(Debug)]
pub enum TerminateError {
    /// PIDs that mean something else to `kill`: 0 is our whole process group,
    /// negative numbers are other groups or everything, and 1 is the init
    /// process.
    Protected,
    /// It has ended. The PID may already belong to another process.
    Gone,
    System(io::Error),
}

impl fmt::Display for TerminateError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Self::Protected => f.write_str("this process cannot be ended from here"),
            Self::Gone => f.write_str("it has already ended"),
            Self::System(e) if e.raw_os_error() == Some(libc::EPERM) => {
                f.write_str("not permitted, it belongs to another user")
            }
            Self::System(e) => e.fmt(f),
        }
    }
}

/// Asks a process to end with SIGTERM, if `pid` is still the process that
/// started at `start`.
///
/// The PID could in theory be reused between the check and the signal. Neither
/// system offers a portable way to close that gap, but it is microseconds
/// instead of the seconds a person takes to answer the prompt.
pub fn terminate(pid: i32, start: u64) -> Result<(), TerminateError> {
    if pid < 2 {
        return Err(TerminateError::Protected);
    }
    if source::start_time(pid) != Some(start) {
        return Err(TerminateError::Gone);
    }
    // SAFETY: kill takes plain integers, and `pid` is a single process.
    if unsafe { libc::kill(pid, libc::SIGTERM) } == 0 {
        Ok(())
    } else {
        Err(TerminateError::System(io::Error::last_os_error()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::process::ExitStatusExt;
    use std::process::Command;

    #[test]
    fn never_signals_a_group_or_init() {
        for pid in [1, 0, -1, i32::MIN] {
            assert!(matches!(terminate(pid, 0), Err(TerminateError::Protected)));
        }
    }

    #[test]
    fn ends_the_right_process_and_only_that_one() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        let start = source::start_time(pid).unwrap();

        // Same PID, different start time: some other process.
        assert!(matches!(
            terminate(pid, start + 1),
            Err(TerminateError::Gone)
        ));
        assert!(child.try_wait().unwrap().is_none(), "must still be running");

        terminate(pid, start).unwrap();
        assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGTERM));
        assert!(matches!(terminate(pid, start), Err(TerminateError::Gone)));
    }
}
