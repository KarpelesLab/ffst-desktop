//! Numbers as the window shows them: a length, a count, how long ago.

/// A length in seconds as `3:48`, or `1:02:07` from an hour up.
pub fn duration(seconds: f64) -> String {
    let total = if seconds.is_finite() {
        seconds.max(0.0).round() as u64
    } else {
        0
    };
    let (h, m, s) = (total / 3600, total / 60 % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// A count in at most four characters: `119`, `1.2K`, `34K`, `5.6M`. Cut,
/// not rounded: 9,999 is `9.9K`.
pub fn count(n: u64) -> String {
    let (unit, per) = match n {
        0..1_000 => return n.to_string(),
        1_000..1_000_000 => ("K", 1_000),
        1_000_000..1_000_000_000 => ("M", 1_000_000),
        _ => ("B", 1_000_000_000),
    };
    let (whole, tenths) = (n / per, n % per / (per / 10));
    if whole < 10 && tenths > 0 {
        format!("{whole}.{tenths}{unit}")
    } else {
        format!("{whole}{unit}")
    }
}

/// `n` things: `1 view`, `3 views`, `1.2K views`.
pub fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

/// How long before `now` the Unix time `then` was: `just now`, `5 minutes
/// ago`, `3 days ago`, `2 years ago`. Empty for no date.
pub fn ago(now: i64, then: i64) -> String {
    if then <= 0 {
        return String::new();
    }
    let secs = (now - then).max(0);
    let (n, unit) = match secs {
        0..60 => return "just now".into(),
        60..3_600 => (secs / 60, "minute"),
        3_600..86_400 => (secs / 3_600, "hour"),
        86_400..604_800 => (secs / 86_400, "day"),
        604_800..2_629_800 => (secs / 604_800, "week"),
        2_629_800..31_557_600 => (secs / 2_629_800, "month"),
        _ => (secs / 31_557_600, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// The Unix time now.
pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(duration(0.0), "0:00");
        assert_eq!(duration(228.345), "3:48");
        assert_eq!(duration(3727.0), "1:02:07");
        assert_eq!(duration(f64::NAN), "0:00");
        assert_eq!(duration(-4.0), "0:00");
    }

    #[test]
    fn counts() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1_000), "1K");
        assert_eq!(count(1_250), "1.2K");
        assert_eq!(count(9_999), "9.9K");
        assert_eq!(count(34_900), "34K");
        assert_eq!(count(999_999), "999K");
        assert_eq!(count(5_600_000), "5.6M");
        assert_eq!(count(2_000_000_000), "2B");
        assert_eq!(plural(1, "view", "views"), "1 view");
        assert_eq!(plural(1_250, "view", "views"), "1.2K views");
    }

    #[test]
    fn relative_dates() {
        let now = 1_800_000_000;
        assert_eq!(ago(now, 0), "");
        assert_eq!(ago(now, now - 5), "just now");
        assert_eq!(ago(now, now + 500), "just now");
        assert_eq!(ago(now, now - 60), "1 minute ago");
        assert_eq!(ago(now, now - 7_200), "2 hours ago");
        assert_eq!(ago(now, now - 3 * 86_400), "3 days ago");
        assert_eq!(ago(now, now - 15 * 86_400), "2 weeks ago");
        assert_eq!(ago(now, now - 70 * 86_400), "2 months ago");
        assert_eq!(ago(now, now - 800 * 86_400), "2 years ago");
    }
}
