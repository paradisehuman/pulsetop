//! Time for one full reading, pulsetop against the `sysinfo` crate.
//!
//!     cargo run --release --example bench
//!
//! Both read the same things: per-core CPU, memory and swap, network and disk
//! counters, and for every process its owner, name, CPU time and memory. The
//! two take turns, so background load hits both alike. There is a pause before
//! each reading because a monitor spends its life asleep, and wakes to a slow
//! clock and cold caches. Pass `--no-pause` to see how much that matters.

use pulsetop::source;
use std::time::{Duration, Instant};
use sysinfo::UpdateKind;
use sysinfo::{DiskRefreshKind, Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System};

const ROUNDS: usize = 100;
const PAUSE: Duration = Duration::from_millis(200);

fn main() {
    let pause = if std::env::args().any(|a| a == "--no-pause") {
        Duration::ZERO
    } else {
        PAUSE
    };
    let mut ours = source::native().unwrap();
    let mut system = System::new().unwrap();
    let mut networks = Networks::new_with_refreshed_list().unwrap();
    let disk_kind = DiskRefreshKind::nothing().with_io_usage();
    let mut disks = Disks::new_with_refreshed_list_specifics(disk_kind).unwrap();
    let process_kind = ProcessRefreshKind::nothing()
        .with_cpu()
        .with_memory()
        .with_user(UpdateKind::OnlyIfNotSet)
        .without_tasks();

    let (mut our_times, mut their_times) = (Vec::new(), Vec::new());
    let mut found = [0, 0];
    // The first rounds fill caches on both sides and are not counted.
    for round in 0..ROUNDS + 5 {
        std::thread::sleep(pause);
        let t = Instant::now();
        found[0] = ours.sample().unwrap().procs.len();
        let a = t.elapsed();

        std::thread::sleep(pause);
        let t = Instant::now();
        system.refresh_cpu_usage();
        system.refresh_memory();
        networks.refresh(true);
        disks.refresh_specifics(true, disk_kind);
        system.refresh_processes_specifics(ProcessesToUpdate::All, true, process_kind);
        found[1] = system.processes().len();
        let b = t.elapsed();

        if round >= 5 {
            our_times.push(a);
            their_times.push(b);
        }
    }
    for (name, times, found) in [
        ("pulsetop", &mut our_times, found[0]),
        ("sysinfo", &mut their_times, found[1]),
    ] {
        times.sort();
        let at = |q: f64| ms(times[(q * (times.len() - 1) as f64) as usize]);
        println!(
            "{name:<9} median {:.2} ms   fastest {:.2} ms   95th {:.2} ms   {found} processes",
            at(0.5),
            at(0.0),
            at(0.95)
        );
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
