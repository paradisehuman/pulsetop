//! Short, fixed-width-friendly text for numbers.

use std::time::Duration;

/// A size in binary units, at most five characters: `0B`, `512K`, `1.2G`.
pub fn bytes(n: u64) -> String {
    if n < 1024 {
        return format!("{n}B");
    }
    let mut value = n as f64;
    let mut unit = 'B';
    for next in ['K', 'M', 'G', 'T', 'P', 'E'] {
        // Compare the rounded value, so 1023.99K becomes 1.0M and not 1024K.
        if value.round() < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if value < 9.95 {
        format!("{value:.1}{unit}")
    } else {
        format!("{value:.0}{unit}")
    }
}

/// A rate in bytes per second: `1.5M/s`.
pub fn rate(per_second: f64) -> String {
    format!("{}/s", bytes(per_second.max(0.0) as u64))
}

/// `3d 04:05` or `04:05:06`.
pub fn uptime(d: Duration) -> String {
    let secs = d.as_secs();
    let (days, h, m, s) = (secs / 86400, secs / 3600 % 24, secs / 60 % 60, secs % 60);
    if days > 0 {
        format!("{days}d {h:02}:{m:02}")
    } else {
        format!("{h:02}:{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bytes_pick_a_readable_unit() {
        let cases = [
            (0, "0B"),
            (1023, "1023B"),
            (1024, "1.0K"),
            (1536, "1.5K"),
            (10 * 1024, "10K"),
            (1024 * 1024 - 1, "1.0M"),
            (1_288_490_189, "1.2G"),
            (u64::MAX, "16E"),
        ];
        for (n, want) in cases {
            assert_eq!(bytes(n), want, "{n}");
        }
    }

    #[test]
    fn bytes_never_exceed_five_characters() {
        for shift in 0..64 {
            for n in [
                1u64 << shift,
                (1u64 << shift).wrapping_sub(1),
                (1u64 << shift) / 3 * 2,
            ] {
                assert!(bytes(n).len() <= 5, "{n} -> {}", bytes(n));
            }
        }
    }

    #[test]
    fn rates_and_uptime() {
        assert_eq!(rate(1536.7), "1.5K/s");
        assert_eq!(rate(-1.0), "0B/s");
        assert_eq!(
            uptime(Duration::from_secs(4 * 3600 + 5 * 60 + 6)),
            "04:05:06"
        );
        assert_eq!(
            uptime(Duration::from_secs(3 * 86400 + 4 * 3600 + 5 * 60)),
            "3d 04:05"
        );
    }
}
