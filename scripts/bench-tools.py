#!/usr/bin/env python3
"""CPU time and memory of pulsetop, htop and btop while they run.

    cargo build --release && scripts/bench-tools.py [seconds]

Each program runs in its own 120x40 pseudo-terminal, refreshing once a second,
all at the same time so that they see the same processes and the same load.
The totals come from the kernel when a program ends, so starting up is
included. Tools that are not installed are skipped.
"""

import fcntl
import os
import pty
import select
import shutil
import signal
import struct
import sys
import tempfile
import termios
import time

SECONDS = float(sys.argv[1]) if len(sys.argv) > 1 else 40
ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
TOOLS = {
    "pulsetop": [os.path.join(ROOT, "target/release/pulsetop")],
    "htop": ["htop", "-d", "10"],
    "btop": ["btop", "-u", "1000"],
}


def start(command, config):
    pid, fd = pty.fork()
    if pid == 0:
        # Default settings, and leave the user's own untouched.
        os.environ.update(TERM="xterm-256color", LANG="en_US.UTF-8")
        os.environ.update(XDG_CONFIG_HOME=config, HTOPRC=config + "/htoprc")
        time.sleep(0.2)  # until the size below is set
        os.execvp(command[0], command)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 40, 120, 0, 0))
    return pid, fd


def main():
    running = {}
    with tempfile.TemporaryDirectory() as config:
        for name, command in TOOLS.items():
            if shutil.which(command[0]):
                running[name] = start(command, config)
            else:
                print(f"{name}: not installed, skipped")
        written = dict.fromkeys(running, 0)
        by_fd = {fd: name for name, (_, fd) in running.items()}
        end = time.monotonic() + SECONDS
        while time.monotonic() < end:
            for fd in select.select(list(by_fd), [], [], 0.2)[0]:
                try:
                    written[by_fd[fd]] += len(os.read(fd, 1 << 16))
                except OSError:
                    sys.exit(f"{by_fd[fd]} ended early")
        print(f"{'':<10}{'CPU':>8}{'peak memory':>14}{'sent to terminal':>19}")
        for name, (pid, fd) in running.items():
            os.kill(pid, signal.SIGKILL)
            _, _, usage = os.wait4(pid, 0)
            os.close(fd)
            cpu = (usage.ru_utime + usage.ru_stime) / SECONDS * 100
            unit = 1 if sys.platform == "darwin" else 1024
            memory = usage.ru_maxrss * unit / 2**20
            sent = written[name] / SECONDS / 1024
            print(f"{name:<10}{cpu:>7.2f}%{memory:>11.1f} MB{sent:>14.1f} KB/s")


main()
