# Benchmarks

Measured on 28 December 2026 at version 1.0.0.

- **macOS:** MacBook Pro, Apple M1 Pro (10 cores), macOS 27.3, about 700
  processes, 490 of them readable. This was a computer in use, with a browser
  open and a load average between 2 and 6, not a quiet test machine.
- **Linux:** Debian 13 in a Docker container on the same computer (kernel
  7.0.14, 10 cores), with 500 idle processes started to fill the table. The
  numbers compare the programs with each other. They do not say how fast a real
  Linux machine is.

Repeat them with:

```bash
cargo run --release --example bench
```

```bash
cargo build --release && scripts/bench-tools.py
```

```bash
cargo run --release --example experiments
```

## The first benchmark was wrong

The first version took readings back to back and reported 1.2 ms each on macOS.
At one reading a second that should be 0.12% of a core. The running program used
0.90%.

Both were right. A monitor sleeps between readings, and wakes to a processor
that has slowed down and to cold caches. The same reading then takes several
times as long:

| macOS, median per reading | pulsetop | `sysinfo` |
|---|---|---|
| Back to back | 0.86 ms | 9.78 ms |
| After a 200 ms pause | 8.0 ms | 31 ms |

Every number below is with a pause. Back to back, pulsetop looks 11 times
faster than `sysinfo`. In use it is about 4 times faster.

## One reading, against `sysinfo`

Both read per-core CPU, memory, swap, network, disks, and every process's
owner, name, CPU time and memory. Two runs of 100 readings each.

| Median (95th percentile) | pulsetop | `sysinfo` 0.40 |
|---|---|---|
| macOS, 700 processes | 8.0 ms (9.8), 8.3 ms (9.9) | 31.1 ms (33.6), 31.3 ms (33.2) |
| Linux, 503 processes | 11.2 ms (12.9), 11.1 ms (13.5) | 22.1 ms (23.5), 21.9 ms (23.9) |

`sysinfo` is a general library that also has to serve programs wanting much
more. Asked for no details at all, it still spends most of this time listing
processes. pulsetop is quicker because it can leave everything else out. One
earlier macOS run gave 3.9 ms against 22.6 ms: expect the numbers to move with
whatever else the computer is doing.

## The running program, against htop and btop

One refresh a second in a 120x40 terminal, all three at the same time, with
default settings. CPU is a percentage of one core and includes starting up. Each
number is one run of 30 to 45 seconds.

| macOS | CPU | Memory |
|---|---|---|
| pulsetop | 0.44, 0.83, 0.54, 0.46% | 8.8 MB |
| htop 3.5.3 | 0.68, 0.71, 0.80, 0.76% | 9.1 MB |
| btop 1.4.8 | 3.31, 3.17, 3.36, 3.32% | 14.3 MB |

| Linux | CPU | Memory |
|---|---|---|
| pulsetop | 1.17, 1.11, 1.06% | 3.4 MB |
| htop 3.4.1 | 2.23, 2.41, 2.06% | 3.8 MB |
| btop 1.3.2 | 1.13, 1.20, 1.20% | 5.9 MB |

pulsetop is in the same class as htop on macOS (one run was worse) and as btop
on Linux. The other two show more than pulsetop does, so this is not a like for
like race. It shows that pulsetop is not a burden on the machine it watches.

## Tried, and kept

| | Before | After |
|---|---|---|
| macOS: whole process table in one `sysctl`, not a call per process | 3.4 ms | 2.1 ms |
| macOS: remember full process names, not look them up each time | 8.1 ms | almost nothing |
| macOS: skip processes we may not read | 6.3 ms | 5.7 ms |
| Sort 700 names by lowercasing each once, not in every comparison | 1.7 ms | 0.26 ms |

Name sorting was a mistake in the first version, found by measuring it.

## Tried, and dropped

**Reading processes on several threads.** It sounds obvious: hundreds of
independent small reads. The wait does get shorter, but the total work grows,
and for a monitor the work is what matters. Nobody notices a reading taking 6 ms
instead of 8.

| | Wait | CPU time |
|---|---|---|
| Linux, 1 thread | 8.0 ms | 7.5 ms |
| Linux, 2 threads | 6.1 ms | 10.8 ms |
| Linux, 4 threads | 6.0 ms | 14.9 ms |
| macOS, 1 thread | 6.3 ms | 5.9 ms |
| macOS, 2 threads | 4.5 ms | 6.4 ms |
| macOS, 4 threads | 4.7 ms | 6.8 ms |

**Keeping every `/proc/<pid>/stat` open on Linux.** Rereading an open file skips
finding it again, and takes 5.0 ms of CPU time instead of 7.5 ms. This one
works, and was still dropped. It needs an open file for every process, and the
usual limit is 1024, so it would need the slow way as well for busy machines. It
also held about 1 MB of kernel memory for 500 processes, in a program that uses
3.4 MB. The saving is a quarter of a percent of one core.

**`NET_RT_IFLIST2` for network traffic on macOS.** The usual call, and wrong:
its counters wrap every 4 GiB for ordinary programs. See the README.

**The kernel's peak memory figure for comparing programs.** The first version of
`bench-tools.py` reported 8.9 MB for both htop and btop on Linux. The figure
includes the process each program replaced, which was the Python script itself.
The script now reads memory while the programs run.
