//! llama-server's log lines on stdout: `M.SS.mmm.uuu L text`, counted from the start of the process.
use std::{
    io::Write,
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

static START: OnceLock<Instant> = OnceLock::new();

pub fn start_clock() {
    START.get_or_init(Instant::now);
}

/// Microseconds since the start of the process.
pub fn clock_us() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

pub fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// A line without a clock, or one that already has it. A closed pipe is not an error here.
pub fn raw(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{text}");
    let _ = out.flush();
}

pub fn line(level: char, text: &str) {
    raw(&format!("{} {level} {text}", stamp(clock_us())));
}

fn stamp(us: u64) -> String {
    format!(
        "{}.{:02}.{:03}.{:03}",
        us / 60_000_000,
        us / 1_000_000 % 60,
        us / 1000 % 1000,
        us % 1000
    )
}

pub fn srv(level: char, function: &str, text: &str) {
    line(level, &format!("srv  {function:>12.12}: {text}"));
}

pub fn slot(level: char, function: &str, id: usize, task: i64, text: &str) {
    line(
        level,
        &format!("slot {function:>12.12}: id {id:>2} | task {task} | {text}"),
    );
}

#[cfg(test)]
mod tests {
    #[test]
    fn minutes_are_not_wrapped_into_hours() {
        assert_eq!(super::stamp(65_004_003), "1.05.004.003");
        assert_eq!(super::stamp(3_600_000_000), "60.00.000.000");
    }
}
