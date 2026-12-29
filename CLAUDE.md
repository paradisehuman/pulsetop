# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

pulsetop is a terminal system monitor for macOS and Linux that reads every number from the OS directly (no `sysinfo` in the program itself; it is a dev-dependency used only as a benchmark baseline).

## Commands

```bash
cargo run -- --demo                          # invented data; needs a real terminal (stdout must be a TTY)
cargo test --locked                          # everything
cargo test --locked rates::tests             # one module's unit tests
cargo test --locked a_reused_pid             # tests whose name contains this
cargo test --locked --test live              # integration tests against the real system
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
```

Benchmarks and the demo recording:

```bash
cargo run --release --example bench          # one reading, against sysinfo
cargo run --release --example experiments    # alternatives that were tried
cargo build --release && scripts/bench-tools.py   # running program against htop and btop
cargo build --release && vhs docs/demo.tape  # regenerates docs/demo.gif
```

CI runs fmt, clippy and tests on both macOS and Linux, plus `cargo check` on Rust 1.88 (the `rust-version` in `Cargo.toml`).

`src/source/linux.rs` and `src/source/macos.rs` are each compiled only on their own platform, so a clean local build, clippy run or test run says nothing about the other one. `linux_parse.rs` is the exception: it is compiled for tests everywhere.

## Architecture

Data flows one way: `Source::sample()` → `RawSample` → `rates::snapshot(prev, cur)` → `Snapshot` → `App` → `ui::draw`. `model.rs` holds the two shapes: raw cumulative counters, and the rates that get drawn.

- **`source/`** returns cumulative counters only, with nothing beyond unit conversion. `source::native()` and `source::start_time()` dispatch by platform; `Demo` implements the same trait. On Linux, `linux.rs` does the file access and `linux_parse.rs` turns text into data.
- **`rates.rs`** is the only place where counters become rates, as a pure function. Handling of counter resets, new devices and reused PIDs belongs here, not in a source.
- **`sampler.rs`** owns the source on its own thread. The interval is changed through a channel, which also wakes the thread; dropping the `Sampler` stops it.
- **`app.rs`** holds all state and key handling, with no terminal or system access. `on_key` returns an `Option<Action>` for anything with an outside effect.
- **`ui.rs`** draws `App` and reads nothing from the system. It takes `&mut App` because `visible_rows(page)` tells the state how many rows fit, which scrolling depends on.
- **`main.rs`** joins it together: the sampler, input and signal threads all send into one `mpsc` queue. The main thread sleeps on it, handles everything waiting, redraws once, and carries out `Action`s. `process.rs` sends the signal.

The release profile uses `panic = "abort"`, so a panic on any thread ends the program after ratatui's hook has restored the terminal.

## Invariants

- **A process is `(pid, start)`**, never a PID alone: in rates, selection, name caching and termination. The unit of `start` differs by platform (microseconds since 1970 on macOS, clock ticks since boot on Linux), so only compare it for equality.
- **Unknown is `None`, not zero**, from the source to the screen, where it is drawn as `-` and sorted last in both directions. On macOS, only root can read other users' processes.
- **Anything without a counterpart in the previous sample, and any counter that went backwards, contributes zero.**
- **Process CPU is a percentage of one core** (can exceed 100); `Snapshot::cpu` and `cores` are 0 to 100.
- **Only hardware devices are counted** for network and disk, since virtual ones repeat the same traffic. In a Linux container with no hardware interface, all but loopback are used.
- **Termination** is SIGTERM only, after `y`, refuses PIDs below 2, and checks the start time again first. In demo mode nothing is signalled, because the invented PIDs may exist.
- **Text from the system goes through `clean()` in `ui.rs`** before drawing: process names can contain terminal control codes.
- macOS struct layouts in `macos.rs` (`kinfo`, `interfaces`) are hand-written byte offsets because `libc` does not declare them.

Some obvious alternatives were tried and rejected on purpose (multi-threaded process reads, keeping `/proc` files open, `NET_RT_IFLIST2`, taking the owner from `/proc/<pid>/stat`). Check the README's design decisions and `docs/benchmarks.md` before reintroducing one. Benchmarks must pause between readings; back to back they look several times faster than real use.

## Things kept in step by hand

- Keys: `on_normal_key` in `app.rs`, `draw_help` and `footer_line` in `ui.rs`, the table in the README, and `docs/demo.tape` if it uses the key.
- Command-line options: `parse` and `HELP` in `cli.rs`, and the README.

## Releasing

Pushing a `v*` tag builds and publishes the binaries. The workflow fails unless the tag matches `version` in `Cargo.toml` and `CHANGELOG.md` has a non-empty `## <version>` section, which becomes the release notes. `Cargo.lock` must carry the new version too, since builds use `--locked`.
