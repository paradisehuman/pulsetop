//! Linux collector: `/proc` and `/sys`.

use super::linux_parse as parse;
use super::users::Users;
use super::{load_average, Source};
use crate::model::{Device, RawProc, RawSample};
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

pub struct Linux {
    users: Users,
    /// Reused for every file, so a refresh does not allocate per process.
    buf: String,
    ns_per_tick: u64,
    page_size: u64,
}

impl Linux {
    pub fn new() -> io::Result<Self> {
        Ok(Self {
            users: Users::default(),
            buf: String::new(),
            ns_per_tick: 1_000_000_000 / sysconf(libc::_SC_CLK_TCK)?,
            page_size: sysconf(libc::_SC_PAGESIZE)?,
        })
    }

    fn processes(&mut self) -> io::Result<Vec<RawProc>> {
        let mut procs = Vec::new();
        for entry in fs::read_dir("/proc")? {
            let Ok(entry) = entry else { continue };
            let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
                continue;
            };
            // The directory, not the files in it: those look like root's when
            // the process has dropped privileges.
            let Ok(directory) = entry.metadata() else {
                continue;
            };
            // Processes come and go while we read. One that is gone is skipped.
            if let Some(p) = self.process(pid, directory.uid()) {
                procs.push(p);
            }
        }
        Ok(procs)
    }

    fn process(&mut self, pid: i32, uid: u32) -> Option<RawProc> {
        let mut file = File::open(format!("/proc/{pid}/stat")).ok()?;
        read_lossy(&mut file, &mut self.buf).ok()?;
        let stat = parse::process(&self.buf)?;
        Some(RawProc {
            pid,
            start: stat.start,
            user: self.users.name(uid),
            name: stat.name.into(),
            cpu_ns: Some(stat.cpu_ticks * self.ns_per_tick),
            mem: Some(stat.rss_pages * self.page_size),
        })
    }

    fn read(&mut self, path: &str) -> io::Result<&str> {
        read_lossy(&mut File::open(path)?, &mut self.buf)?;
        Ok(&self.buf)
    }
}

impl Source for Linux {
    fn sample(&mut self) -> io::Result<RawSample> {
        let at = Instant::now();
        let cores = parse::cores(self.read("/proc/stat")?);
        let mem = parse::memory(self.read("/proc/meminfo")?);
        // Containers and hardened systems may hide these two. An empty list
        // is better than no monitor at all.
        let net = self
            .read("/proc/net/dev")
            .map(parse::network)
            .unwrap_or_default();
        let disk = self
            .read("/proc/diskstats")
            .map(parse::disks)
            .unwrap_or_default();
        let uptime = parse::uptime(self.read("/proc/uptime")?).unwrap_or(0.0);
        Ok(RawSample {
            at,
            cores,
            mem,
            net: hardware_or_all(net, "/sys/class/net"),
            disk: hardware_only(disk, "/sys/block"),
            load: load_average(),
            uptime: Duration::from_secs_f64(uptime.max(0.0)),
            procs: self.processes()?,
        })
    }
}

/// Partitions, loop devices, RAID and LVM volumes repeat the traffic of the
/// disk below them. Only real hardware has a `device` link.
fn hardware_only(devices: Vec<Device>, class: &str) -> Vec<Device> {
    let class = Path::new(class);
    devices
        .into_iter()
        .filter(|d| class.join(&d.name).join("device").exists())
        .collect()
}

/// Bridges and tunnels repeat traffic too, but inside a container the only
/// interface is a virtual one, so fall back to everything.
fn hardware_or_all(devices: Vec<Device>, class: &str) -> Vec<Device> {
    let hardware = hardware_only(devices.clone(), class);
    if hardware.is_empty() {
        devices
    } else {
        hardware
    }
}

/// Start time of `pid`, in the same unit as [`RawProc::start`].
pub fn start_time(pid: i32) -> Option<u64> {
    let mut buf = String::new();
    read_lossy(&mut File::open(format!("/proc/{pid}/stat")).ok()?, &mut buf).ok()?;
    parse::process(&buf).map(|p| p.start)
}

/// Process names are arbitrary bytes, so this cannot insist on UTF-8.
fn read_lossy(file: &mut File, buf: &mut String) -> io::Result<()> {
    let mut bytes = std::mem::take(buf).into_bytes();
    bytes.clear();
    let result = file.read_to_end(&mut bytes);
    *buf = String::from_utf8(bytes)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    result.map(|_| ())
}

fn sysconf(name: libc::c_int) -> io::Result<u64> {
    // SAFETY: sysconf takes a plain integer and touches no memory of ours.
    let value = unsafe { libc::sysconf(name) };
    if value > 0 {
        Ok(value as u64)
    } else {
        Err(io::Error::last_os_error())
    }
}
