//! Invented data that looks alive, for trying the interface and for recording
//! it without showing anyone's real processes. The same elapsed time always
//! gives the same numbers.

use super::Source;
use crate::model::{CoreTicks, Device, Memory, RawProc, RawSample};
use std::io;
use std::time::{Duration, Instant};

const GIB: f64 = (1u64 << 30) as f64;
const MIB: f64 = (1u64 << 20) as f64;
const CORES: u32 = 8;
/// How finely the invented rates are added up into counters.
const STEP: f64 = 0.05;

/// Name, user, average CPU in percent of one core, memory in MiB. A negative
/// CPU value stands for a process we are not allowed to inspect.
const PROCS: &[(&str, &str, f64, f64)] = &[
    ("init", "root", -1.0, 0.0),
    ("rustc", "alex", 142.0, 1240.0),
    ("cargo", "alex", 18.0, 96.0),
    ("firefox", "alex", 24.0, 1830.0),
    ("Isolated Web Content", "alex", 31.0, 612.0),
    ("postgres", "postgres", 12.0, 348.0),
    ("postgres: writer", "postgres", 2.5, 41.0),
    ("node", "alex", 9.0, 412.0),
    ("rust-analyzer", "alex", 46.0, 2210.0),
    ("ffmpeg", "alex", 88.0, 286.0),
    ("window-server", "root", -1.0, 0.0),
    ("logd", "root", -1.0, 0.0),
    ("nginx: master", "root", -1.0, 0.0),
    ("nginx: worker", "www", 3.2, 24.0),
    ("nginx: worker", "www", 2.8, 23.0),
    ("redis-server", "redis", 4.1, 58.0),
    ("sshd", "root", -1.0, 0.0),
    ("zsh", "alex", 0.1, 6.0),
    ("tmux: server", "alex", 0.6, 12.0),
    ("vim", "alex", 0.4, 38.0),
    ("git", "alex", 1.4, 17.0),
    ("python3", "alex", 7.5, 164.0),
    ("music-player", "alex", 5.2, 231.0),
    ("mail-sync", "alex", 0.9, 88.0),
    ("backup-agent", "root", -1.0, 0.0),
    ("cron", "root", -1.0, 0.0),
    ("pulsetop", "alex", 0.3, 5.0),
];

pub struct Demo {
    began: Instant,
    /// Time already added to the counters.
    counted: f64,
    core_busy: [f64; CORES as usize],
    /// Received, sent, read, written.
    io: [f64; 4],
    cpu_secs: Vec<f64>,
}

impl Default for Demo {
    fn default() -> Self {
        Self {
            began: Instant::now(),
            counted: 0.0,
            core_busy: [0.0; CORES as usize],
            io: [0.0; 4],
            cpu_secs: vec![0.0; PROCS.len()],
        }
    }
}

impl Demo {
    fn sample_at(&mut self, elapsed: f64) -> RawSample {
        while self.counted + STEP <= elapsed {
            self.advance(self.counted);
            self.counted += STEP;
        }
        let t = self.counted;
        RawSample {
            at: self.began + Duration::from_secs_f64(t),
            cores: (0..CORES)
                .map(|id| CoreTicks {
                    id,
                    busy: (self.core_busy[id as usize] * 1e6) as u64,
                    total: (t * 1e6) as u64,
                })
                .collect(),
            mem: Memory {
                total: 16 << 30,
                used: ((9.6 + 1.5 * wave(t, 23.0, 0.0)) * GIB) as u64,
                swap_total: 4 << 30,
                swap_used: ((0.6 + 0.2 * wave(t, 41.0, 1.0)) * GIB) as u64,
            },
            net: vec![device("net0", self.io[0], self.io[1])],
            disk: vec![device("disk0", self.io[2], self.io[3])],
            load: [
                3.4 + wave(t, 31.0, 0.0),
                3.1 + 0.4 * wave(t, 67.0, 0.5),
                2.8,
            ],
            uptime: Duration::from_secs_f64(3.0 * 86_400.0 + 15_240.0 + t),
            procs: PROCS
                .iter()
                .zip(&self.cpu_secs)
                .zip(0..)
                .map(|((&(name, user, cpu, mem), &secs), i)| RawProc {
                    pid: if i == 0 { 1 } else { 400 + i * 137 },
                    start: 1,
                    user: user.into(),
                    name: name.into(),
                    cpu_ns: (cpu >= 0.0).then_some((secs * 1e9) as u64),
                    mem: (cpu >= 0.0).then(|| {
                        let drift = 1.0 + 0.04 * wave(t, 17.0, f64::from(i));
                        (mem * drift * MIB) as u64
                    }),
                })
                .collect(),
        }
    }

    /// Adds one [`STEP`] of activity, starting at time `t`, to every counter.
    fn advance(&mut self, t: f64) {
        for (i, busy) in self.core_busy.iter_mut().enumerate() {
            let i = i as f64;
            let load = 0.42
                + 0.24 * wave(t, 9.0 + i, i)
                + 0.18 * wave(t, 3.1 + i * 0.3, i * 2.0)
                + 0.12 * wave(t, 1.3, i * 1.7);
            *busy += load.clamp(0.02, 1.0) * STEP;
        }
        let burst = |period: f64, phase: f64| wave(t, period, phase).max(0.0).powi(2);
        self.io[0] += (0.3 + 9.0 * burst(13.0, 0.0) + 1.5 * burst(2.3, 1.0)) * MIB * STEP;
        self.io[1] += (0.1 + 1.2 * burst(11.0, 2.0) + 0.3 * burst(1.9, 0.0)) * MIB * STEP;
        self.io[2] += (0.5 + 60.0 * burst(17.0, 3.0) + 8.0 * burst(2.7, 0.0)) * MIB * STEP;
        self.io[3] += (0.8 + 28.0 * burst(7.0, 1.0) + 5.0 * burst(1.7, 2.0)) * MIB * STEP;
        for (i, (secs, p)) in self.cpu_secs.iter_mut().zip(PROCS).enumerate() {
            let swing = 1.0 + 0.6 * wave(t, 6.0 + i as f64 * 0.7, i as f64);
            *secs += p.2.max(0.0) / 100.0 * swing * STEP;
        }
    }
}

impl Source for Demo {
    fn sample(&mut self) -> io::Result<RawSample> {
        Ok(self.sample_at(self.began.elapsed().as_secs_f64()))
    }
}

/// A sine wave between -1 and 1.
fn wave(t: f64, period: f64, phase: f64) -> f64 {
    (t / period * std::f64::consts::TAU + phase).sin()
}

fn device(name: &str, read: f64, written: f64) -> Device {
    Device {
        name: name.into(),
        read: read as u64,
        written: written as u64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rates;

    #[test]
    fn demo_data_is_repeatable_and_plausible() {
        let run = || {
            let mut demo = Demo::default();
            let mut prev = demo.sample_at(0.0);
            (1..60)
                .map(|t| {
                    let cur = demo.sample_at(f64::from(t));
                    let snap = rates::snapshot(&prev, cur.clone());
                    prev = cur;
                    snap
                })
                .collect::<Vec<_>>()
        };
        let snaps = run();
        assert_eq!(snaps, run());
        for s in &snaps {
            assert!((1.0..=100.0).contains(&s.cpu), "{}", s.cpu);
            assert!(s.mem.used < s.mem.total);
            assert!(s.net.read > 0.0 && s.disk.written > 0.0);
            assert!(s.procs.iter().any(|p| p.cpu.is_none()));
        }
        let mut rows = snaps.iter().flat_map(|s| &s.procs);
        assert!(rows.any(|p| p.cpu > Some(100.0)), "nothing multi-threaded");
    }
}
