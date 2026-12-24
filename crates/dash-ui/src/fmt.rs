//! Numbers and times as words. Pure, so the tests run without a browser (`civil` aside, which needs the local zone).

pub fn gb(mib: f64) -> String {
    format!("{:.1} GB", mib / 1024.0)
}

/// Small amounts of memory read better in MiB: 0.0 GB of spill hides 40 MiB.
pub fn mem(mib: f64) -> String {
    if mib.abs().round() < 1024.0 {
        format!("{mib:.0} MiB")
    } else {
        gb(mib)
    }
}

pub fn file_size(bytes: Option<u64>) -> String {
    bytes.map_or("missing".into(), |b| {
        format!("{:.2} GB", b as f64 / 1_073_741_824.0)
    })
}

/// 16384 as "16,384".
pub fn count(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn span(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    let (d, h, m) = (s / 86400, s % 86400 / 3600, s % 3600 / 60);
    match (d, h, m) {
        (0, 0, 0) => format!("{s}s"),
        (0, 0, _) => format!("{m}m {}s", s % 60),
        (0, _, _) => format!("{h}h {m}m"),
        _ => format!("{d}d {h}h"),
    }
}

/// Seconds as in a list of calls, without the unit. A short time is not no time.
pub fn tenths(s: f64) -> String {
    if s >= 100.0 {
        format!("{s:.0}")
    } else if s > 0.0 && s < 0.05 {
        "<0.1".into()
    } else {
        format!("{s:.1}")
    }
}

pub fn secs(s: f64) -> String {
    tenths(s) + " s"
}

pub fn ms(v: f64) -> String {
    if v.round() < 1000.0 {
        format!("{v:.0} ms")
    } else {
        format!("{:.1} s", v / 1000.0)
    }
}

/// A value with just enough digits to compare it with its neighbours.
pub fn short(v: f64) -> String {
    let a = v.abs();
    if a >= 1000.0 {
        let sign = if v < 0.0 { "-" } else { "" };
        format!("{sign}{}", count(a.round() as u64))
    } else if a >= 100.0 || v.fract() == 0.0 {
        format!("{v:.0}")
    } else if a >= 1.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    }
}

/// A value and its unit, with memory and time in the size people read.
pub fn with_unit(v: f64, unit: &str) -> String {
    match unit {
        "" => short(v),
        "%" => format!("{}%", short(v)),
        "MiB" => mem(v),
        "ms" => ms(v),
        "s" => format!("{} s", short(v)),
        "C" | "°C" => format!("{} °C", short(v)),
        _ => format!("{} {unit}", short(v)),
    }
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn percent(part: f64) -> String {
    format!("{:.0}%", (part * 100.0).clamp(0.0, 100.0))
}

/// Everything outside the unreserved set is escaped, so an id can go in any part of an address.
pub fn url(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub fn clock(ts: f64, seconds: bool) -> String {
    let d = civil(ts);
    if seconds {
        format!("{:02}:{:02}:{:02}", d.3, d.4, d.5)
    } else {
        format!("{:02}:{:02}", d.3, d.4)
    }
}

/// "24 Dec 03:12"
pub fn stamp(ts: f64) -> String {
    let d = civil(ts);
    format!(
        "{} {} {:02}:{:02}",
        d.2,
        MONTHS[d.1 as usize % 12],
        d.3,
        d.4
    )
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Local year, month from 0, day, hour, minute, second.
fn civil(ts: f64) -> (u32, u32, u32, u32, u32, u32) {
    let d = js_sys::Date::new(&(ts * 1000.0).into());
    (
        d.get_full_year(),
        d.get_month(),
        d.get_date(),
        d.get_hours(),
        d.get_minutes(),
        d.get_seconds(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_well() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(16384), "16,384");
        assert_eq!(count(1234567), "1,234,567");
        assert_eq!(short(23.44), "23.4");
        assert_eq!(short(0.5), "0.50");
        assert_eq!(short(-1500.0), "-1,500");
        assert_eq!(mem(40.0), "40 MiB");
        assert_eq!(mem(1023.6), "1.0 GB");
        assert_eq!(ms(999.7), "1.0 s");
        assert_eq!(mem(7577.6), "7.4 GB");
        assert_eq!(ms(4200.0), "4.2 s");
        assert_eq!(file_size(None), "missing");
        assert_eq!(percent(0.427), "43%");
    }

    #[test]
    fn spans_keep_two_units() {
        assert_eq!(span(9.7), "9s");
        assert_eq!(span(75.0), "1m 15s");
        assert_eq!(span(7805.0), "2h 10m");
        assert_eq!(span(100_000.0), "1d 3h");
        assert_eq!(span(-3.0), "0s");
    }

    #[test]
    fn ids_are_safe_in_addresses() {
        assert_eq!(
            url("novel/foundry e2b&x=1"),
            "novel%2Ffoundry%20e2b%26x%3D1"
        );
        assert_eq!(url("é"), "%C3%A9");
    }
}
