//! Turns two raw samples into one snapshot. Pure arithmetic, no system access.

use crate::model::{CoreTicks, Device, IoRate, ProcRow, RawSample, Snapshot};
use std::collections::HashMap;

/// The rates between `prev` and `cur`.
///
/// Anything without a counterpart in `prev` (a new device, core or process)
/// contributes zero, because its counter covers its whole lifetime and not the
/// interval. Counters that went backwards count as zero for the same reason.
pub fn snapshot(prev: &RawSample, cur: RawSample) -> Snapshot {
    let secs = cur.at.saturating_duration_since(prev.at).as_secs_f64();
    let cores = core_usage(&prev.cores, &cur.cores);
    let cpu = if cores.is_empty() {
        0.0
    } else {
        cores.iter().sum::<f64>() / cores.len() as f64
    };

    let before: HashMap<(i32, u64), Option<u64>> = prev
        .procs
        .iter()
        .map(|p| ((p.pid, p.start), p.cpu_ns))
        .collect();
    let procs = cur
        .procs
        .into_iter()
        .map(|p| {
            let cpu = p.cpu_ns.map(|now| {
                let then = before.get(&(p.pid, p.start)).copied().flatten();
                let used = now.saturating_sub(then.unwrap_or(now));
                per_second(used, secs) / 1e9 * 100.0
            });
            ProcRow {
                pid: p.pid,
                start: p.start,
                user: p.user,
                name: p.name,
                cpu,
                mem: p.mem,
            }
        })
        .collect();

    Snapshot {
        cpu,
        cores,
        mem: cur.mem,
        net: io_rate(&prev.net, &cur.net, secs),
        disk: io_rate(&prev.disk, &cur.disk, secs),
        load: cur.load,
        uptime: cur.uptime,
        procs,
    }
}

fn per_second(amount: u64, secs: f64) -> f64 {
    if secs > 0.0 {
        amount as f64 / secs
    } else {
        0.0
    }
}

fn core_usage(prev: &[CoreTicks], cur: &[CoreTicks]) -> Vec<f64> {
    cur.iter()
        .map(|c| {
            let Some(p) = prev.iter().find(|p| p.id == c.id) else {
                return 0.0;
            };
            let total = c.total.saturating_sub(p.total);
            let busy = c.busy.saturating_sub(p.busy).min(total);
            if total == 0 {
                0.0
            } else {
                busy as f64 / total as f64 * 100.0
            }
        })
        .collect()
}

fn io_rate(prev: &[Device], cur: &[Device], secs: f64) -> IoRate {
    let mut sum = IoRate::default();
    for c in cur {
        if let Some(p) = prev.iter().find(|p| p.name == c.name) {
            sum.read += per_second(c.read.saturating_sub(p.read), secs);
            sum.written += per_second(c.written.saturating_sub(p.written), secs);
        }
    }
    sum
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{CoreTicks, Device, Memory, RawProc};
    use std::time::{Duration, Instant};

    fn sample(at: Instant) -> RawSample {
        RawSample {
            at,
            cores: vec![],
            mem: Memory::default(),
            net: vec![],
            disk: vec![],
            load: [0.0; 3],
            uptime: Duration::ZERO,
            procs: vec![],
        }
    }

    /// Two empty samples, two seconds apart.
    fn pair() -> (RawSample, RawSample) {
        let t = Instant::now();
        (sample(t), sample(t + Duration::from_secs(2)))
    }

    fn core(id: u32, busy: u64, total: u64) -> CoreTicks {
        CoreTicks { id, busy, total }
    }

    fn dev(name: &str, read: u64, written: u64) -> Device {
        Device {
            name: name.into(),
            read,
            written,
        }
    }

    fn process(pid: i32, start: u64, cpu_ns: Option<u64>) -> RawProc {
        RawProc {
            pid,
            start,
            user: "u".into(),
            name: "p".into(),
            cpu_ns,
            mem: None,
        }
    }

    #[test]
    fn core_usage_is_busy_share_of_elapsed_ticks() {
        let (mut a, mut b) = pair();
        a.cores = vec![core(0, 100, 1000), core(1, 0, 1000)];
        b.cores = vec![core(0, 150, 1100), core(1, 100, 1100)];
        let s = snapshot(&a, b);
        assert_eq!(s.cores, vec![50.0, 100.0]);
        assert_eq!(s.cpu, 75.0);
    }

    #[test]
    fn a_core_that_just_came_online_reads_zero() {
        let (mut a, mut b) = pair();
        a.cores = vec![core(0, 0, 0)];
        b.cores = vec![core(0, 100, 100), core(7, 9000, 9999)];
        assert_eq!(snapshot(&a, b).cores, vec![100.0, 0.0]);
    }

    #[test]
    fn device_rates_are_per_second_and_summed() {
        let (mut a, mut b) = pair();
        a.net = vec![dev("en0", 1000, 0), dev("en1", 0, 0)];
        b.net = vec![dev("en0", 3000, 500), dev("en1", 2000, 0)];
        let s = snapshot(&a, b);
        assert_eq!(s.net.read, 2000.0);
        assert_eq!(s.net.written, 250.0);
    }

    #[test]
    fn a_counter_that_goes_backwards_is_zero() {
        let (mut a, mut b) = pair();
        a.disk = vec![dev("sda", 5000, 100)];
        b.disk = vec![dev("sda", 10, 300)];
        let s = snapshot(&a, b);
        assert_eq!(s.disk.read, 0.0);
        assert_eq!(s.disk.written, 100.0);
    }

    #[test]
    fn a_new_device_does_not_add_its_lifetime_total() {
        let (a, mut b) = pair();
        b.disk = vec![dev("usb", 1 << 40, 1 << 40)];
        assert_eq!(snapshot(&a, b).disk.read, 0.0);
    }

    #[test]
    fn two_busy_threads_read_as_200_percent() {
        let (mut a, mut b) = pair();
        a.procs = vec![process(9, 1, Some(0))];
        b.procs = vec![process(9, 1, Some(4_000_000_000))];
        assert_eq!(snapshot(&a, b).procs[0].cpu, Some(200.0));
    }

    #[test]
    fn a_reused_pid_does_not_inherit_cpu_time() {
        let (mut a, mut b) = pair();
        a.procs = vec![process(9, 1, Some(0))];
        b.procs = vec![process(9, 2, Some(4_000_000_000))];
        assert_eq!(snapshot(&a, b).procs[0].cpu, Some(0.0));
    }

    #[test]
    fn unreadable_cpu_time_stays_unknown() {
        let (mut a, mut b) = pair();
        a.procs = vec![process(9, 1, None)];
        b.procs = vec![process(9, 1, None)];
        assert_eq!(snapshot(&a, b).procs[0].cpu, None);
    }

    #[test]
    fn no_elapsed_time_gives_zero_not_nan() {
        let (mut a, mut b) = pair();
        b.at = a.at;
        a.cores = vec![core(0, 5, 10)];
        b.cores = vec![core(0, 5, 10)];
        a.net = vec![dev("en0", 0, 0)];
        b.net = vec![dev("en0", 10, 10)];
        a.procs = vec![process(9, 1, Some(0))];
        b.procs = vec![process(9, 1, Some(10))];
        let s = snapshot(&a, b);
        assert_eq!((s.cpu, s.net.read, s.procs[0].cpu), (0.0, 0.0, Some(0.0)));
    }
}
