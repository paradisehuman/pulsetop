//! Runs the real collector on the machine the tests run on.

use pulsetop::{rates, source};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[test]
fn totals_are_plausible() {
    let s = source::native().unwrap().sample().unwrap();
    let cpus = std::thread::available_parallelism().unwrap().get();
    assert!(s.cores.len() >= cpus, "{} cores", s.cores.len());
    assert!(s.mem.total > 256 << 20, "{:?}", s.mem);
    assert!(s.mem.used > 0 && s.mem.used < s.mem.total, "{:?}", s.mem);
    assert!(s.uptime > Duration::from_secs(1));
}

#[test]
fn a_busy_thread_reads_as_one_core() {
    let mut src = source::native().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let spinner = std::thread::spawn({
        let stop = stop.clone();
        move || while !stop.load(Ordering::Relaxed) {}
    });
    let before = src.sample().unwrap();
    std::thread::sleep(Duration::from_millis(1000));
    let after = src.sample().unwrap();
    stop.store(true, Ordering::Relaxed);
    spinner.join().unwrap();

    let snap = rates::snapshot(&before, after);
    let me = std::process::id() as i32;
    let row = snap.procs.iter().find(|p| p.pid == me).expect("own pid");
    let cpu = row.cpu.expect("own CPU time is readable");
    // Wide on purpose: shared CI machines steal time. A wrong time unit is off
    // by a factor of ten or more and still fails.
    assert!((40.0..220.0).contains(&cpu), "{cpu}%");
    assert!(row.mem.unwrap() > 1 << 20, "{:?}", row.mem);
    assert!(snap.cpu > 0.0);
}

#[test]
fn start_time_matches_the_sample_and_is_none_for_a_missing_process() {
    let s = source::native().unwrap().sample().unwrap();
    let me = std::process::id() as i32;
    let row = s.procs.iter().find(|p| p.pid == me).unwrap();
    assert_eq!(source::start_time(me), Some(row.start));
    assert_eq!(source::start_time(i32::MAX), None);
}

/// A program that has dropped privileges is "not dumpable", and Linux then
/// shows its files in /proc as owned by root.
#[cfg(target_os = "linux")]
#[test]
fn the_owner_is_right_for_a_process_that_dropped_privileges() {
    let mut src = source::native().unwrap();
    let me = std::process::id() as i32;
    let mut owner = || {
        let s = src.sample().unwrap();
        s.procs.iter().find(|p| p.pid == me).unwrap().user.clone()
    };
    let before = owner();
    // SAFETY: prctl with these arguments only sets a flag on this process.
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 0) };
    let after = owner();
    unsafe { libc::prctl(libc::PR_SET_DUMPABLE, 1) };
    assert_eq!(before, after);
}
