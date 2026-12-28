//! Parsers for the text files under `/proc`. They take text and return data,
//! so they are compiled and tested on every platform.

use crate::model::{CoreTicks, Device, Memory};

#[derive(Debug, PartialEq)]
pub struct ProcStat<'a> {
    pub name: &'a str,
    /// Clock ticks since boot.
    pub start: u64,
    /// User plus system time, in clock ticks.
    pub cpu_ticks: u64,
    pub rss_pages: u64,
}

/// Per-core lines of `/proc/stat`.
pub fn cores(stat: &str) -> Vec<CoreTicks> {
    stat.lines()
        .filter_map(|line| {
            let (id, rest) = line.strip_prefix("cpu")?.split_once(' ')?;
            let id = id.parse().ok()?;
            // user nice system idle iowait irq softirq steal. The guest fields
            // that follow are already included in user and nice.
            let t: Vec<u64> = numbers(rest).take(8).collect();
            let idle = t.get(3)? + t.get(4)?;
            let total = t.iter().sum();
            Some(CoreTicks {
                id,
                busy: total - idle,
                total,
            })
        })
        .collect()
}

/// `/proc/meminfo`. "Used" is what could not be handed to a new program.
pub fn memory(meminfo: &str) -> Memory {
    let field = |name: &str| -> Option<u64> {
        let rest = meminfo
            .lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix(':'))?;
        Some(numbers(rest).next()? * 1024)
    };
    let get = |name| field(name).unwrap_or(0);
    let available = field("MemAvailable").unwrap_or_else(|| {
        // Kernels before 3.14 have no estimate.
        get("MemFree") + get("Buffers") + get("Cached") + get("SReclaimable")
    });
    let (total, swap_total) = (get("MemTotal"), get("SwapTotal"));
    Memory {
        total,
        used: total.saturating_sub(available),
        swap_total,
        swap_used: swap_total.saturating_sub(get("SwapFree")),
    }
}

/// `/proc/net/dev`, every interface except loopback.
pub fn network(dev: &str) -> Vec<Device> {
    dev.lines()
        .filter_map(|line| {
            let (name, rest) = line.split_once(':')?;
            let name = name.trim();
            let mut n = numbers(rest);
            let read = n.next()?;
            let written = n.nth(7)?;
            (name != "lo").then(|| Device {
                name: name.into(),
                read,
                written,
            })
        })
        .collect()
}

/// `/proc/diskstats`, every line. The caller drops partitions.
pub fn disks(diskstats: &str) -> Vec<Device> {
    // The kernel always counts 512-byte sectors here, whatever the disk uses.
    const SECTOR: u64 = 512;
    diskstats
        .lines()
        .filter_map(|line| {
            let mut words = line.split_ascii_whitespace().skip(2);
            let name = words.next()?.to_owned();
            // reads, merged, sectors read, ms, writes, merged, sectors written
            let read: u64 = words.nth(2)?.parse().ok()?;
            let written: u64 = words.nth(3)?.parse().ok()?;
            Some(Device {
                name,
                read: read.saturating_mul(SECTOR),
                written: written.saturating_mul(SECTOR),
            })
        })
        .collect()
}

/// `/proc/<pid>/stat`.
pub fn process(stat: &str) -> Option<ProcStat<'_>> {
    // The name is in parentheses, unescaped, and may itself contain
    // parentheses and spaces. The last `)` is the only safe landmark.
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let name = stat.get(open + 1..close)?;
    // Field 3 (state) is the first word here, so field N is word N - 3.
    let mut words = stat[close + 1..].split_ascii_whitespace();
    let user: u64 = words.nth(14 - 3)?.parse().ok()?;
    let system: u64 = words.next()?.parse().ok()?;
    let start = words.nth(22 - 16)?.parse().ok()?;
    let rss_pages = words.nth(24 - 23)?.parse().ok()?;
    Some(ProcStat {
        name,
        start,
        cpu_ticks: user + system,
        rss_pages,
    })
}

/// The first number in `/proc/uptime`, in seconds.
pub fn uptime(uptime: &str) -> Option<f64> {
    uptime.split_ascii_whitespace().next()?.parse().ok()
}

/// The leading whitespace-separated numbers in `text`.
fn numbers(text: &str) -> impl Iterator<Item = u64> + '_ {
    text.split_ascii_whitespace().map_while(|w| w.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cores_skip_the_total_line_and_do_not_count_guest_time_twice() {
        let text = "cpu  300 0 200 1000 100 0 0 0 50 0\n\
                    cpu0 100 10 50 800 40 5 5 10 90 0\n\
                    cpu3 1 0 1 8 0 0 0 0 0 0\n\
                    intr 12345 0 0\nctxt 99\n";
        assert_eq!(
            cores(text),
            vec![
                CoreTicks {
                    id: 0,
                    busy: 180,
                    total: 1020
                },
                CoreTicks {
                    id: 3,
                    busy: 2,
                    total: 10
                },
            ]
        );
    }

    #[test]
    fn memory_uses_the_kernel_estimate_of_available() {
        let text = "MemTotal:       16000 kB\nMemFree:         1000 kB\n\
                    MemAvailable:   10000 kB\nBuffers:          500 kB\n\
                    Cached:          8000 kB\nSwapTotal:       2000 kB\nSwapFree:        1500 kB\n";
        assert_eq!(
            memory(text),
            Memory {
                total: 16000 * 1024,
                used: 6000 * 1024,
                swap_total: 2000 * 1024,
                swap_used: 500 * 1024,
            }
        );
    }

    #[test]
    fn memory_without_an_estimate_adds_up_the_reclaimable_parts() {
        let text = "MemTotal: 16000 kB\nMemFree: 1000 kB\nBuffers: 500 kB\n\
                    Cached: 8000 kB\nSReclaimable: 300 kB\n";
        assert_eq!(memory(text).used, (16000 - 9800) * 1024);
    }

    #[test]
    fn network_reads_names_that_touch_their_first_number() {
        let text = "Inter-|   Receive                                                |  Transmit\n\
             \x20face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n\
             \x20   lo:  777 1 0 0 0 0 0 0 777 1 0 0 0 0 0 0\n\
             \x20 eth0:123456 10 0 0 0 0 0 0 654 9 0 0 0 0 0 0\n";
        assert_eq!(
            network(text),
            vec![Device {
                name: "eth0".into(),
                read: 123456,
                written: 654
            }]
        );
    }

    #[test]
    fn disks_convert_sectors_to_bytes() {
        let text =
            "   8  0 sda 100 5 2000 30 50 6 4000 70 0 80 100\n   8  1 sda1 1 0 8 0 0 0 0 0 0 0 0\n";
        let d = disks(text);
        assert_eq!(
            d[0],
            Device {
                name: "sda".into(),
                read: 2000 * 512,
                written: 4000 * 512
            }
        );
        assert_eq!(d.len(), 2);
    }

    #[test]
    fn process_names_may_contain_spaces_and_parentheses() {
        let text = "42 (a) b (c) S 1 42 42 0 -1 4194560 100 0 0 0 70 30 0 0 20 0 1 0 5555 1000000 250 18446744073709551615 1 1 0\n";
        assert_eq!(
            process(text),
            Some(ProcStat {
                name: "a) b (c",
                start: 5555,
                cpu_ticks: 100,
                rss_pages: 250
            })
        );
    }

    #[test]
    fn malformed_text_is_skipped_not_fatal() {
        for text in [
            "",
            "garbage",
            "42 (sh",
            "42 (sh) S 1 2",
            ")(",
            "cpu0 x y",
            "eth0:",
            "8 0 sda 1",
        ] {
            assert_eq!(process(text), None, "{text:?}");
            assert!(cores(text).is_empty(), "{text:?}");
            assert!(network(text).is_empty(), "{text:?}");
            assert!(disks(text).is_empty(), "{text:?}");
            assert_eq!(memory(text), Memory::default(), "{text:?}");
        }
    }

    #[test]
    fn uptime_takes_the_first_number() {
        assert_eq!(uptime("350735.47 234388.90\n"), Some(350735.47));
        assert_eq!(uptime(""), None);
    }
}
