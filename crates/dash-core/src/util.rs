//! Small helpers with no state of their own.
use std::{
    io::{Read, Seek, SeekFrom},
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use time::{
    OffsetDateTime, UtcOffset, format_description::BorrowedFormatItem, macros::format_description,
};

const DAY_TIME: &[BorrowedFormatItem] =
    format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]");
const SPACED: &[BorrowedFormatItem] =
    format_description!("[year]-[month]-[day] [hour]:[minute]:[second]");
const FILE: &[BorrowedFormatItem] =
    format_description!("[year][month][day]-[hour][minute][second]");

/// The offset at launch. On Linux the `time` crate refuses to read it once there are several threads.
static OFFSET: std::sync::OnceLock<UtcOffset> = std::sync::OnceLock::new();

/// Call first thing in `main`, before any thread is started.
pub fn remember_time_zone() {
    if let Ok(o) = UtcOffset::current_local_offset() {
        let _ = OFFSET.set(o);
    }
}

/// Whether a model with this status takes memory.
pub fn is_up(status: &str) -> bool {
    ["loaded", "loading"].contains(&status)
}

pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

/// Seconds since the program started, by a clock that nobody can set. For how long something lasts.
pub fn steady() -> f64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed().as_secs_f64()
}

fn local(ts: f64) -> OffsetDateTime {
    let t = OffsetDateTime::from_unix_timestamp(ts as i64).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    let offset = UtcOffset::local_offset_at(t)
        .ok()
        .or_else(|| OFFSET.get().copied())
        .unwrap_or(UtcOffset::UTC);
    t.to_offset(offset)
}

/// `2026-12-24T03:29:00`, local time.
pub fn stamp(ts: f64) -> String {
    local(ts).format(DAY_TIME).unwrap_or_default()
}

/// `2026-12-24 03:29:00`, local time.
pub fn stamp_spaced(ts: f64) -> String {
    local(ts).format(SPACED).unwrap_or_default()
}

/// `20261224-032900`, local time, for file names.
pub fn stamp_file(ts: f64) -> String {
    local(ts).format(FILE).unwrap_or_default()
}

/// Kept in files, so it must never change.
pub fn hash(bytes: &[u8]) -> String {
    format!("{:016x}", dash_data::store::fnv(bytes))
}

/// Size and time of a file, to see whether it is worth reading again. None when it is not there.
pub fn mark(path: &Path) -> Option<(u64, Option<SystemTime>)> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.len(), m.modified().ok()))
}

pub fn tail(path: &Path, max_lines: usize, max_bytes: u64) -> Vec<String> {
    let read = || -> std::io::Result<Vec<u8>> {
        let mut f = std::fs::File::open(path)?;
        let size = f.metadata()?.len();
        f.seek(SeekFrom::Start(size.saturating_sub(max_bytes)))?;
        let mut buf = Vec::new();
        f.take(max_bytes).read_to_end(&mut buf)?;
        Ok(buf)
    };
    let text = read()
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(max_lines)..]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

pub async fn port_open(host: &str, port: u16, timeout: Duration) -> bool {
    matches!(
        tokio::time::timeout(timeout, tokio::net::TcpStream::connect((host, port))).await,
        Ok(Ok(_))
    )
}

/// The last part of a path written on either system.
pub fn base_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn safe_name(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_.-".contains(c) {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Writes beside the file, then renames over it, so a crash never leaves half a file.
pub fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, text)?;
    // On Windows another program, such as a virus scanner, can hold the file for a moment.
    let mut tries = 0;
    loop {
        match std::fs::rename(&tmp, path) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < 5 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            done => return done,
        }
    }
}

/// Text of a file written by hand, without the mark some Windows editors put at its start.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    let text = std::fs::read_to_string(path)?;
    Ok(text
        .strip_prefix('\u{feff}')
        .map(str::to_string)
        .unwrap_or(text))
}

pub fn round(v: f64, places: i32) -> f64 {
    let k = 10f64.powi(places);
    (v * k).round() / k
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_hashes() {
        assert_eq!(base_name(r"D:\Shiro\a b.gguf"), "a b.gguf");
        assert_eq!(base_name("/x/y.gguf"), "y.gguf");
        assert_eq!(safe_name("a b/ä.x"), "a_b__.x");
        assert_eq!(hash(b"a"), "af63dc4c8601ec8c");
    }

    #[test]
    fn tail_gives_the_last_lines() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("l");
        std::fs::write(&p, "a\nb\r\nc\n").unwrap();
        assert_eq!(tail(&p, 2, 100), ["b", "c"]);
        assert!(tail(&d.path().join("none"), 2, 100).is_empty());
    }
}
