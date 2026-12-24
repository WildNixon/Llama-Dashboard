//! Local wall-clock time to unix seconds.
use time::{PrimitiveDateTime, macros::format_description};

/// `YYYY-MM-DD HH:MM:SS` in this PC's time zone, with or without a fraction of the second. In the hour that happens twice in autumn one of the two is taken.
pub fn unix(text: &str) -> Option<f64> {
    let format = format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
    let (whole, part) = text.trim().split_once('.').unwrap_or((text.trim(), "0"));
    if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part: f64 = format!("0.{part}").parse().ok()?;
    let local = PrimitiveDateTime::parse(whole, format).ok()?;
    Some(zone::unix(local)? + part)
}

#[cfg(windows)]
mod zone {
    use time::{PrimitiveDateTime, UtcOffset};

    pub fn unix(local: PrimitiveDateTime) -> Option<f64> {
        // The offset belongs to the moment, which needs the offset: the second guess is right.
        let mut moment = local.assume_utc();
        for _ in 0..2 {
            moment = local.assume_offset(UtcOffset::local_offset_at(moment).ok()?);
        }
        Some(moment.unix_timestamp() as f64)
    }
}

/// The time crate refuses to ask for the local offset in a program with several threads here, so the C library does it.
#[cfg(unix)]
mod zone {
    use std::ffi::{c_char, c_int, c_long};
    use time::PrimitiveDateTime;

    /// `struct tm` as Linux, macOS and the BSDs have it.
    #[repr(C)]
    struct Tm {
        sec: c_int,
        min: c_int,
        hour: c_int,
        mday: c_int,
        mon: c_int,
        year: c_int,
        wday: c_int,
        yday: c_int,
        isdst: c_int,
        gmtoff: c_long,
        zone: *const c_char,
    }

    unsafe extern "C" {
        fn mktime(tm: *mut Tm) -> i64;
    }

    pub fn unix(local: PrimitiveDateTime) -> Option<f64> {
        let mut tm = Tm {
            sec: local.second().into(),
            min: local.minute().into(),
            hour: local.hour().into(),
            mday: local.day().into(),
            mon: c_int::from(u8::from(local.month())) - 1,
            year: local.year() - 1900,
            wday: 0,
            yday: 0,
            // "Find out whether it is summer time."
            isdst: -1,
            gmtoff: 0,
            zone: std::ptr::null(),
        };
        // SAFETY: the structure has the platform's layout and lives through the call.
        let seconds = unsafe { mktime(&mut tm) };
        (seconds != -1).then_some(seconds as f64)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_real_time_and_nonsense() {
        let at = super::unix("2026-06-15 12:00:00").unwrap();
        // 12:00 UTC, moved by at most 14 hours.
        assert!((at - 1_781_524_800.0).abs() <= 14.0 * 3600.0, "{at}");
        assert_eq!(super::unix("2026-06-15 12:00:00.250"), Some(at + 0.25));
        assert_eq!(super::unix("2026-06-15 12:00:00.x"), None);
        assert_eq!(super::unix("2026-13-15 12:00:00"), None);
        assert_eq!(super::unix("yesterday"), None);
    }
}
