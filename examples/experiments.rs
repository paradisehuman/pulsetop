//! Alternatives that were tried for the slowest parts, next to what pulsetop
//! does. The results are discussed in docs/benchmarks.md.
//!
//!     cargo run --release --example experiments

use std::hint::black_box;
use std::time::{Duration, Instant};

type Variant<'a> = (&'a str, Box<dyn FnMut() -> usize + 'a>);

/// Runs the variants in turn, so background load hits all of them alike, with
/// a pause before each. A monitor sleeps between readings, and wakes to a slow
/// clock and cold caches. Without the pause everything looks several times
/// faster than it is in use.
fn race(title: &str, mut variants: Vec<Variant>) {
    const ROUNDS: usize = 40;
    const PAUSE: Duration = Duration::from_millis(100);
    println!("\n{title}");
    let mut times = vec![Vec::with_capacity(ROUNDS); variants.len()];
    let mut cpu = vec![0.0; variants.len()];
    for round in 0..ROUNDS + 2 {
        for (i, (_, run)) in variants.iter_mut().enumerate() {
            std::thread::sleep(PAUSE);
            let before = cpu_time();
            let t = Instant::now();
            black_box(run());
            if round >= 2 {
                cpu[i] += (cpu_time() - before) / ROUNDS as f64;
                times[i].push(t.elapsed().as_secs_f64() * 1e6);
            }
        }
    }
    for (((name, _), times), cpu) in variants.iter().zip(&mut times).zip(cpu) {
        times.sort_by(f64::total_cmp);
        println!(
            "  {name:<46} median {:>5.0} µs   CPU time {cpu:>5.0} µs",
            times[ROUNDS / 2],
        );
    }
}

/// User and system time of all our threads, in microseconds.
fn cpu_time() -> f64 {
    // SAFETY: rusage is plain integers, and getrusage fills exactly one.
    let usage = unsafe {
        let mut usage: libc::rusage = std::mem::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, &mut usage);
        usage
    };
    let micros = |t: libc::timeval| t.tv_sec as f64 * 1e6 + t.tv_usec as f64;
    micros(usage.ru_utime) + micros(usage.ru_stime)
}

/// Splits `items` over `threads` new threads and adds up what `f` returns.
fn spread<T: Sync>(items: &[T], threads: usize, f: impl Fn(&T) -> usize + Sync) -> usize {
    std::thread::scope(|scope| {
        let workers: Vec<_> = items
            .chunks(items.len().div_ceil(threads).max(1))
            .map(|chunk| scope.spawn(|| chunk.iter().map(&f).sum::<usize>()))
            .collect();
        workers.into_iter().map(|w| w.join().unwrap()).sum()
    })
}

fn main() {
    platform::run();

    let sample = pulsetop::source::native().unwrap().sample().unwrap();
    let names: Vec<_> = sample.procs.iter().map(|p| p.name.clone()).collect();
    let numbers = || (0..names.len()).collect::<Vec<_>>();
    race(
        &format!("Sorting {} processes by name, ignoring case", names.len()),
        vec![
            (
                "lowercase both names in every comparison",
                Box::new(|| {
                    let mut rows = numbers();
                    rows.sort_unstable_by(|&a, &b| {
                        names[a].to_lowercase().cmp(&names[b].to_lowercase())
                    });
                    rows[0]
                }),
            ),
            (
                "lowercase each name once (used)",
                Box::new(|| {
                    let mut rows = numbers();
                    rows.sort_by_cached_key(|&i| names[i].to_lowercase());
                    rows[0]
                }),
            ),
        ],
    );
}

#[cfg(target_os = "macos")]
mod platform {
    use super::{race, spread};
    use std::ffi::c_int;
    use std::{mem, ptr};

    const KINFO_SIZE: usize = 648;

    pub fn run() {
        let table_with_owners = table();
        let pids: Vec<i32> = table_with_owners.iter().map(|p| p.0).collect();
        // SAFETY: no preconditions.
        let me = unsafe { libc::geteuid() };
        let ours: Vec<i32> = table_with_owners
            .iter()
            .filter(|p| p.1 == me || me == 0)
            .map(|p| p.0)
            .collect();
        println!("{} processes", pids.len());
        race(
            "Listing processes with owner, start time and short name",
            vec![
                (
                    "whole table in one sysctl (used)",
                    Box::new(|| table().len()),
                ),
                (
                    "list PIDs, then proc_pidinfo for each",
                    Box::new(|| all_pids().into_iter().filter(|&p| info(p)).count()),
                ),
            ],
        );
        race(
            "CPU time and memory of every process",
            vec![
                (
                    "proc_pid_rusage for all",
                    Box::new(|| pids.iter().map(|&p| usage(p)).sum()),
                ),
                (
                    "proc_pid_rusage for those we may read (used)",
                    Box::new(|| ours.iter().map(|&p| usage(p)).sum()),
                ),
                (
                    "proc_pidinfo for those we may read",
                    Box::new(|| ours.iter().map(|&p| task_info(p)).sum()),
                ),
                (
                    "the first, on 2 threads",
                    Box::new(|| spread(&pids, 2, |&p| usage(p))),
                ),
                (
                    "the first, on 4 threads",
                    Box::new(|| spread(&pids, 4, |&p| usage(p))),
                ),
            ],
        );
        race(
            "Full names from executable paths",
            vec![(
                "looked up on every refresh (pulsetop caches)",
                Box::new(|| pids.iter().map(|&p| path(p)).sum()),
            )],
        );
    }

    /// PID and owner of every process.
    fn table() -> Vec<(i32, u32)> {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0];
        let mut len = 4000 * KINFO_SIZE;
        let mut buf = vec![0u8; len];
        // SAFETY: `len` is the real size of `buf`.
        let rc = unsafe {
            let out = buf.as_mut_ptr().cast();
            libc::sysctl(mib.as_mut_ptr(), 4, out, &mut len, ptr::null_mut(), 0)
        };
        assert_eq!(rc, 0);
        buf[..len]
            .as_chunks::<KINFO_SIZE>()
            .0
            .iter()
            .map(|e| {
                let word = |at: usize| u32::from_ne_bytes(e[at..at + 4].try_into().unwrap());
                (word(40) as i32, word(420))
            })
            .collect()
    }

    fn all_pids() -> Vec<i32> {
        let mut pids = vec![0i32; 8000];
        let size = (pids.len() * 4) as c_int;
        // SAFETY: `size` is the size of the buffer in bytes.
        let n = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), size) };
        pids.truncate(n.max(0) as usize);
        pids
    }

    /// Full details for our own processes, the short form for the rest.
    fn info(pid: i32) -> bool {
        const SHORT: c_int = 13;
        const SHORT_SIZE: usize = 64;
        // SAFETY: both buffers are at least as large as the size passed.
        unsafe {
            let mut full: libc::proc_bsdinfo = mem::zeroed();
            let size = mem::size_of_val(&full) as c_int;
            let out = ptr::from_mut(&mut full).cast();
            if libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, out, size) == size {
                return true;
            }
            let mut short = [0u8; SHORT_SIZE];
            let out = short.as_mut_ptr().cast();
            libc::proc_pidinfo(pid, SHORT, 0, out, SHORT_SIZE as c_int) > 0
        }
    }

    fn usage(pid: i32) -> usize {
        // SAFETY: flavor V0 writes one rusage_info_v0.
        unsafe {
            let mut info: libc::rusage_info_v0 = mem::zeroed();
            let out = ptr::from_mut(&mut info).cast::<libc::rusage_info_t>();
            libc::proc_pid_rusage(pid, libc::RUSAGE_INFO_V0, out);
            info.ri_phys_footprint as usize & 1
        }
    }

    /// CPU time and resident memory, the call htop uses.
    fn task_info(pid: i32) -> usize {
        // SAFETY: the size passed is the size of the struct.
        unsafe {
            let mut info: libc::proc_taskinfo = mem::zeroed();
            let size = mem::size_of_val(&info) as c_int;
            let out = ptr::from_mut(&mut info).cast();
            libc::proc_pidinfo(pid, libc::PROC_PIDTASKINFO, 0, out, size);
            info.pti_resident_size as usize & 1
        }
    }

    fn path(pid: i32) -> usize {
        let mut buf = [0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
        // SAFETY: the real length of the buffer is passed.
        unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr().cast(), buf.len() as u32) }.max(0)
            as usize
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{race, spread};
    use std::fs::{self, File};
    use std::io::Read;
    use std::os::unix::fs::FileExt;

    pub fn run() {
        let pids: Vec<i32> = fs::read_dir("/proc")
            .unwrap()
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok())
            .collect();
        println!("{} processes", pids.len());
        let open: Vec<File> = pids
            .iter()
            .filter_map(|p| File::open(format!("/proc/{p}/stat")).ok())
            .collect();
        println!("{} files kept open for one variant", open.len());
        race(
            "Reading /proc/<pid>/stat of every process",
            vec![
                (
                    "open, read, close (used)",
                    Box::new(|| {
                        let mut buf = Vec::new();
                        pids.iter().map(|&p| read(p, &mut buf)).sum()
                    }),
                ),
                (
                    "a new buffer for every file",
                    Box::new(|| {
                        pids.iter()
                            .filter_map(|p| fs::read(format!("/proc/{p}/stat")).ok())
                            .map(|b| b.len())
                            .sum()
                    }),
                ),
                (
                    "keep every file open and reread it",
                    Box::new(|| {
                        let mut buf = [0; 1024];
                        open.iter()
                            .map(|f| f.read_at(&mut buf, 0).unwrap_or(0))
                            .sum()
                    }),
                ),
                (
                    "2 threads",
                    Box::new(|| spread(&pids, 2, |&p| read(p, &mut Vec::new()))),
                ),
                (
                    "4 threads",
                    Box::new(|| spread(&pids, 4, |&p| read(p, &mut Vec::new()))),
                ),
            ],
        );
    }

    fn read(pid: i32, buf: &mut Vec<u8>) -> usize {
        buf.clear();
        File::open(format!("/proc/{pid}/stat"))
            .and_then(|mut f| f.read_to_end(buf))
            .unwrap_or(0)
    }
}
