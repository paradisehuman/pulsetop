# pulsetop design

## Intent

A live terminal system monitor in Rust, in the family of htop and btop: CPU,
memory, disk, network and the process list. The repository should also show how
it was built: decisions, tests and measured numbers, including failures.

## Goals

- macOS and Linux, one binary, no root needed.
- Read every number from the operating system directly.
- Sort, filter, scroll, change the refresh rate, end a process after a
  confirmation.
- The interface stays responsive however slow a reading is.
- README with demo GIF, architecture diagram, design decisions and benchmarks.
- CI on both systems, small commits, tagged v1.0.0 with binaries.

## Non-goals for v1.0

Windows, per-process network use, GPU, temperatures, containers, config files,
history on disk.

## Anti-goals

- Showing a made-up zero where the real answer is "not allowed to know".
- Benchmark claims or failed experiments that were not actually run.
- Publishing anyone's real process list in the demo GIF.

## Approaches

1. **Own collectors (chosen by the project owner).** Mach, sysctl, libproc and
   IOKit on macOS; `/proc` and `/sys` on Linux. More work and some `unsafe`, but
   the interesting decisions are ours and can be measured.
2. **The `sysinfo` crate.** Quicker and includes Windows, but the hard part is
   somebody else's. It is used only as a benchmark baseline.

## Structure

- **Source**: one per platform, returns raw cumulative counters. No arithmetic.
- **Rates**: a pure function from two raw samples to one snapshot.
- **Sampler**: a background thread that owns the source and sends snapshots.
- **App**: state and key handling, no terminal access.
- **UI**: draws the app state with `ratatui`, no system access.
- **Demo source**: deterministic invented data behind `--demo`, marked on screen.

`unsafe` is confined to the macOS source and the few libc calls that need it.

## Rules

- A counter that goes backwards (reset, reused PID) gives a rate of zero.
- A process is identified by PID and start time, so a reused PID is not
  credited with its predecessor's CPU time.
- Process CPU is a percentage of one core, as in htop and top.
- Values we may not read are shown as `-` and sort below every real value.
- Loopback traffic and virtual or stacked disks are left out of the totals.
- Ending a process sends SIGTERM, only after `y`, and only if the PID still
  belongs to the process that was selected.
- The terminal is restored on normal exit, on error and on panic.

## Testing

Rate arithmetic, Linux parsing from saved text, key handling, rendering into an
in-memory terminal, and a live smoke test of the real source on each CI system.

## Benchmarks

Time per refresh against `sysinfo`; CPU use and memory of the running program
against htop and btop, with the method and machine written down. Experiments
that lost are recorded with their numbers.

## Left to the builder

Colours, exact layout at small sizes, key aliases, crate versions.
