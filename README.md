# pulsetop

[![CI](https://github.com/paradisehuman/pulsetop/actions/workflows/ci.yml/badge.svg)](https://github.com/paradisehuman/pulsetop/actions/workflows/ci.yml)

A terminal system monitor for macOS and Linux, written in Rust. It shows live
CPU, memory, swap, network and disk use, and lets you sort, filter and end
processes.

It reads every number from the operating system itself instead of through a
library. That makes it small (one binary of about 1 MB) and is where most of the
interesting decisions below come from.

![pulsetop showing invented demo data](docs/demo.gif)

The recording uses `pulsetop --demo`, which shows invented data.

## Install

Download a binary for macOS or Linux from the
[latest release](https://github.com/paradisehuman/pulsetop/releases/latest), or
build it with Rust 1.88 or newer:

```bash
cargo install --git https://github.com/paradisehuman/pulsetop
```

The macOS binaries are not signed by Apple. If you download one with a browser,
macOS will refuse to open it until you run
`xattr -d com.apple.quarantine pulsetop`.

## Use

```bash
pulsetop                 # one reading a second
pulsetop --interval 250  # four a second
pulsetop --demo          # invented data
```

| Key | |
|---|---|
| `↑` `↓` `PgUp` `PgDn` `Home` `End` | select a process |
| `/` | filter by name, user or PID |
| `s`, `r` | sort by the next column, reverse the order |
| `k` | end the selected process, after asking |
| `+` `-` | refresh slower, faster |
| `Esc` | clear the selection, then the filter |
| `?`, `q` | help, quit |

A process's CPU is a percentage of one core, so eight busy threads read 800%.
On macOS, only root may see what other users' processes use. pulsetop shows `-`
for those. Run it with `sudo` to see everything.

## How it works

```mermaid
flowchart TB
    subgraph T1 [Sampler thread]
        S["<b>source</b><br/>macOS, Linux or demo"] -- raw counters --> R["<b>rates</b><br/>pure arithmetic"]
    end
    subgraph T2 [Input thread]
        K["<b>key presses</b>"]
    end
    R -- snapshot --> Q
    K --> Q
    subgraph T3 [Main thread]
        Q(["event queue"]) --> A["<b>app</b><br/>sort, filter, selection"]
        A --> U["<b>ui</b><br/>draws one frame"]
        A -. after y .-> P["<b>process</b><br/>checks again, sends SIGTERM"]
    end
```

The only thing that flows back is a new refresh rate, from `app` to the sampler.

| File | Job |
|---|---|
| [`source/`](src/source) | Reads counters: [macOS](src/source/macos.rs), [Linux](src/source/linux.rs), [demo](src/source/demo.rs) |
| [`rates.rs`](src/rates.rs) | Turns two readings into percentages and bytes per second |
| [`sampler.rs`](src/sampler.rs) | Takes readings on time, on its own thread |
| [`app.rs`](src/app.rs) | All state, and what each key does |
| [`ui.rs`](src/ui.rs) | Draws the state |
| [`process.rs`](src/process.rs) | Ends processes safely |

## Design decisions

**Sources return counters, not rates.** The system reports totals since boot.
Turning them into rates is the part that is easy to get wrong: counters reset,
disks appear, PIDs are reused. Keeping that in one pure function means each of
those cases has a plain unit test and no platform code can get it wrong.

**A process is a PID and a start time.** PIDs are reused. Without the start
time, a new process could be charged for the CPU time of an old one, or be
ended in its place. `k` checks both again just before sending the signal. It
sends SIGTERM only, and refuses PID 0 and negative numbers, which `kill` would
take to mean a whole group of processes.

**Unknown is not zero.** A value we are not allowed to read is `None` from the
source to the screen, drawn as `-`, and sorted last in either direction. A zero
there would be a lie, and one that is easy to believe.

**Readings have their own thread.** One takes about 8 ms on macOS, and longer on
a busy machine. The main thread sleeps on a queue until a reading, a key or a signal
arrives, so keys respond at once and nothing runs in between.

**The network counter that wraps.** On macOS the well-known way to read network
traffic (`NET_RT_IFLIST2`) gave 4,080,892,928 bytes when `netstat` said
25,555,729,996. The difference is five times 2³²: ordinary programs get a
counter cut to 32 bits, which wraps every 4 GiB. A less known call,
`IFMIB_IFALLDATA`, matches `netstat` to the byte.

**Real hardware only.** Bytes that go through a VPN also go through the Wi-Fi
interface, and writes to a mounted disk image also reach the disk below it.
Tunnels, bridges, partitions and disk images are left out so that nothing is
counted twice.

**Who owns a process on Linux.** The owner of `/proc/<pid>/stat` looks like the
obvious answer, but the kernel shows that file as root's once a process has
dropped privileges, as web server workers do. The directory keeps the true
owner. There is a test that fails with the obvious version.

**Process names are not trusted.** Any program can put terminal control codes in
its name. They are replaced before drawing.

## Benchmarks

One refresh a second on an Apple M1 Pro, all at the same time, default settings:

| | macOS, 700 processes | | Linux container, 500 processes | |
|---|---|---|---|---|
| | **CPU** | **Memory** | **CPU** | **Memory** |
| pulsetop | 0.4 to 0.8% | 8.8 MB | 1.1 to 1.2% | 3.4 MB |
| htop | 0.7 to 0.8% | 9.1 MB | 2.1 to 2.4% | 3.8 MB |
| btop | 3.2 to 3.4% | 14.3 MB | 1.1 to 1.2% | 5.9 MB |

One full reading takes 8 ms on macOS, against 31 ms with the `sysinfo` crate,
and 11 ms against 22 ms on Linux. htop and btop show more than pulsetop does,
so read the table as "no burden", not as a race won.

What did not work:

- **The first benchmark.** It took readings back to back and said 1.2 ms. In
  use, the processor has slowed down and its caches are cold between readings,
  and the same work takes several times longer.
- **More threads.** Four threads cut the wait by a quarter on Linux and doubled
  the CPU time.
- **Keeping process files open on Linux.** A third less work, but one open file
  per process, against a usual limit of 1024.

[All numbers, the method and how to repeat them](docs/benchmarks.md)

## Development

```bash
cargo test
cargo clippy --all-targets -- -D warnings
```

[CI](.github/workflows/ci.yml) runs formatting, lints and tests on macOS and
Linux. Some tests use the real system: one keeps a thread busy and checks that
it reads as about one core, another ends a real child process.

The [design](docs/superpowers/specs/2026-12-28-pulsetop-design.md) and
[plan](docs/superpowers/plans/2026-12-28-pulsetop.md) were written before the
code.

## License

[MIT](LICENSE)
