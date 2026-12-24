//! One self-contained HTML page for a run: no scripts, no outside files, everything escaped, readable when printed.
use crate::stats::{self, short, thousands};
use dash_types::*;
use std::fmt::Write;
use time::{OffsetDateTime, PrimitiveDateTime, UtcOffset, macros::format_description};

const CSS: &str = include_str!("report.css");
/// Lines the chart can tell apart. The table lists every model anyway.
const LINES: usize = 4;

/// `speed` is the run's `tps` history, drawn as an inline SVG.
pub fn html(run: &Run, speed: &History) -> String {
    let clock = Clock::of(run);
    let title = if run.name.is_empty() {
        format!("{}: {}", run.project, run.profile)
    } else {
        run.name.clone()
    };
    let mut h = String::with_capacity(16 * 1024);
    let _ = write!(
        h,
        "<!DOCTYPE html>\n<html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
         <meta name=\"color-scheme\" content=\"light dark\">\
         <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
         <title>Run {} · {}</title><style>{CSS}</style></head><body><main>",
        run.id,
        esc(&title)
    );
    head(&mut h, run, &title, &clock);
    tiles(&mut h, run);
    warnings(&mut h, run, &clock);
    chart(&mut h, speed, &clock);
    models(&mut h, &run.summary);
    slowest(&mut h, &run.summary);
    settings(&mut h, run);
    let _ = write!(
        h,
        "<footer>Run {} · times are {} · speeds are tokens per second</footer></main></body></html>",
        run.id, clock.name
    );
    h
}

fn head(h: &mut String, run: &Run, title: &str, clock: &Clock) {
    let (mark, word) = match run.status {
        RunStatus::Active => ("●", "Still running"),
        RunStatus::Finished => ("✓", "Finished"),
        RunStatus::Failed => ("✕", "Failed"),
        RunStatus::Abandoned => ("!", "Not closed properly"),
    };
    let when = match run.ended {
        Some(end) => format!(
            "{} to {} ({})",
            clock.day(run.started),
            clock.day(end),
            duration(end - run.started)
        ),
        None => format!("since {}", clock.day(run.started)),
    };
    let _ = write!(
        h,
        "<header><h1>{}</h1><p><span class=\"status {}\">{mark} {word}</span> {when}</p>\
         <p class=\"dim\">Project {} · profile {} · engine {}</p></header>",
        esc(title),
        word.split(' ').next().unwrap_or("").to_lowercase(),
        esc(&run.project),
        esc(&run.profile),
        esc(or_dash(&run.engine)),
    );
}

fn tiles(h: &mut String, run: &Run) {
    let s = &run.summary;
    let problems = s.rejected + s.errors + s.truncated;
    let parts: Vec<String> = [
        (s.rejected, "refused"),
        (s.errors, "failed"),
        (s.truncated, "cut short"),
        (s.cancelled, "cancelled"),
    ]
    .iter()
    .filter(|p| p.0 > 0)
    .map(|p| format!("{} {}", thousands(p.0), p.1))
    .collect();
    let note = |parts: Vec<String>, none: &str| {
        if parts.is_empty() {
            none.to_string()
        } else {
            parts.join(", ")
        }
    };
    let reuse = stats::reuse_pct(s.prompt_tokens, s.reused_tokens);
    let items = [
        (
            "Calls",
            thousands(s.calls),
            format!("{} good", thousands(s.ok)),
            false,
        ),
        (
            "Problems",
            thousands(problems),
            note(parts, "none"),
            problems > 0,
        ),
        (
            "Output speed",
            number(s.tps_p50, ""),
            "tokens per second, middle call".into(),
            false,
        ),
        (
            "First token",
            ms(s.ttft_p50_ms),
            format!("slowest 5%: {}", ms(s.ttft_p95_ms)),
            false,
        ),
        (
            "Tokens written",
            thousands(s.out_tokens),
            match s.unknown_tokens {
                0 => format!("{} prompt tokens read", thousands(s.prompt_tokens)),
                n => format!(
                    "{} prompt tokens read; not known for {} that broke off",
                    thousands(s.prompt_tokens),
                    if n == 1 {
                        "1 call".into()
                    } else {
                        format!("{} calls", thousands(n))
                    }
                ),
            },
            false,
        ),
        (
            "Prompt reused",
            reuse.map_or("–".into(), |p| format!("{p:.0}%")),
            format!("{} tokens", thousands(s.reused_tokens)),
            false,
        ),
        (
            "Card memory",
            number(s.vram_peak_mib, " MiB"),
            format!(
                "highest; in ordinary memory: {}",
                number(s.spill_peak_mib, " MiB")
            ),
            s.spill_peak_mib.is_some_and(|m| m > 300.0),
        ),
        (
            "Restarts",
            s.restarts.to_string(),
            String::new(),
            s.restarts > 0,
        ),
    ];
    h.push_str("<section class=\"tiles\" aria-label=\"Summary\">");
    for (label, value, note, bad) in items {
        let _ = write!(
            h,
            "<div class=\"tile\"><span>{label}</span><b>{}{value}</b><small>{note}</small></div>",
            if bad { "<i class=\"bad\">!</i> " } else { "" }
        );
    }
    h.push_str("</section>");
}

fn warnings(h: &mut String, run: &Run, clock: &Clock) {
    h.push_str("<section><h2>What went wrong</h2>");
    if run.summary.warnings.is_empty() {
        h.push_str("<p class=\"dim\">No warnings were recorded.</p></section>");
        return;
    }
    h.push_str(
        "<table><thead><tr><th>Time</th><th>Kind</th><th>What happened</th></tr></thead><tbody>",
    );
    for e in &run.summary.warnings {
        let (class, word) = match e.severity {
            Severity::Problem => ("bad", "✕ Problem"),
            Severity::Warning => ("warn", "! Warning"),
            Severity::Info => ("dim", "Note"),
        };
        let _ = write!(
            h,
            "<tr><td class=\"time\">{}</td><td class=\"{class}\">{word}</td><td class=\"wide\">{}</td></tr>",
            clock.day(e.ts),
            esc(&e.text)
        );
    }
    h.push_str("</tbody></table></section>");
}

fn models(h: &mut String, s: &RunSummary) {
    if s.by_model.is_empty() {
        return;
    }
    h.push_str(
        "<section><h2>By model</h2><table><thead><tr><th>Model</th><th class=\"n\">Calls</th><th class=\"n\">Not OK</th>\
         <th class=\"n\">Speed</th><th class=\"n\">First token</th><th class=\"n\">Slowest 5%</th>\
         <th class=\"n\">Read</th><th class=\"n\">Reused</th><th class=\"n\">Written</th></tr></thead><tbody>",
    );
    for m in &s.by_model {
        let _ = write!(
            h,
            "<tr><td class=\"wide\">{}{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td>\
             <td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td></tr>",
            esc(&m.model),
            if m.draft_tokens > 0 {
                format!(
                    "<br><small>{:.0}% of {} drafted tokens accepted</small>",
                    m.draft_accepted as f64 / m.draft_tokens as f64 * 100.0,
                    thousands(m.draft_tokens)
                )
            } else {
                String::new()
            },
            thousands(m.calls),
            thousands(m.not_ok),
            number(m.tps_p50, ""),
            ms(m.ttft_p50_ms),
            ms(m.ttft_p95_ms),
            thousands(m.prompt_tokens),
            thousands(m.reused_tokens),
            thousands(m.out_tokens),
        );
    }
    h.push_str("</tbody></table></section>");
}

fn slowest(h: &mut String, s: &RunSummary) {
    if s.slowest.is_empty() {
        return;
    }
    h.push_str(
        "<section><h2>Slowest calls</h2><table><thead><tr><th>Ended</th><th>Model</th><th class=\"n\">Took</th>\
         <th class=\"n\">Reading</th><th class=\"n\">Writing</th><th class=\"n\">Prompt</th><th class=\"n\">Written</th>\
         <th class=\"n\">Speed</th><th>Result</th></tr></thead><tbody>",
    );
    for c in &s.slowest {
        let result = match c.status {
            CallStatus::Ok => "OK",
            CallStatus::Rejected => "refused",
            CallStatus::Error => "failed",
            CallStatus::Cancelled => "cancelled",
            CallStatus::Truncated => "cut short",
        };
        let reason = c
            .reason
            .as_deref()
            .map_or(String::new(), |r| format!("<br><small>{}</small>", esc(r)));
        let _ = write!(
            h,
            "<tr><td class=\"time\">{}</td><td class=\"wide\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td>\
             <td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"n\">{}</td><td class=\"wide\">{result}{reason}</td></tr>",
            esc(&c.time.replace('T', " ")),
            esc(&c.model),
            seconds(c.total_s),
            seconds(c.prompt_s),
            seconds(c.gen_s),
            thousands(c.prompt_tokens + c.reused_tokens),
            thousands(c.out_tokens),
            number(stats::output_speed(c), ""),
        );
    }
    h.push_str("</tbody></table></section>");
}

fn settings(h: &mut String, run: &Run) {
    if run.settings.is_empty() {
        return;
    }
    h.push_str("<section><h2>Settings</h2><table><tbody>");
    for (k, v) in &run.settings {
        let _ = write!(
            h,
            "<tr><th class=\"wide\">{}</th><td class=\"wide\">{}</td></tr>",
            esc(k),
            esc(v)
        );
    }
    h.push_str("</tbody></table></section>");
}

/// The drawing area inside the SVG, in its own units.
const W: f64 = 900.0;
const H: f64 = 260.0;
const LEFT: f64 = 48.0;
const TOP: f64 = 12.0;
const BOTTOM: f64 = 28.0;
const RIGHT: f64 = 12.0;

fn chart(h: &mut String, speed: &History, clock: &Clock) {
    h.push_str("<section><h2>Output speed</h2>");
    let with_data: Vec<&Series> = speed
        .series
        .iter()
        .filter(|s| s.points.iter().any(|p| p.v.is_some_and(f64::is_finite)))
        .collect();
    let span = speed.to - speed.from;
    if with_data.is_empty() || span <= 0.0 {
        h.push_str("<p class=\"dim\">No speeds were recorded during this run.</p></section>");
        return;
    }
    let top = with_data
        .iter()
        .flat_map(|s| s.points.iter().filter_map(|p| p.v))
        .filter(|v| v.is_finite())
        .fold(0.0, f64::max);
    let step = nice_step(top / 4.0);
    let max = (top / step).ceil().max(1.0) * step;
    let x = |t: f64| LEFT + ((t - speed.from) / span).clamp(0.0, 1.0) * (W - LEFT - RIGHT);
    let y = |v: f64| TOP + (1.0 - v / max) * (H - TOP - BOTTOM);

    let shown = &with_data[..with_data.len().min(LINES)];
    if with_data.len() > 1 {
        h.push_str("<p class=\"legend\">");
        for (i, s) in shown.iter().enumerate() {
            let _ = write!(
                h,
                "<span><i class=\"key k{}\"></i>{}</span>",
                i + 1,
                esc(series_name(s))
            );
        }
        if with_data.len() > LINES {
            let _ = write!(
                h,
                "<span>{} more in the table below</span>",
                with_data.len() - LINES
            );
        }
        h.push_str("</p>");
    }
    let _ = write!(
        h,
        "<svg viewBox=\"0 0 {W} {H}\" role=\"img\" aria-label=\"Output speed over time, in tokens per second. \
         Highest {}.\">",
        short(top)
    );
    let mut v = 0.0;
    while v <= max + step / 2.0 {
        let at = y(v);
        let _ = write!(
            h,
            "<line class=\"{}\" x1=\"{LEFT}\" x2=\"{:.0}\" y1=\"{at:.1}\" y2=\"{at:.1}\"/>\
             <text class=\"tick\" x=\"{:.0}\" y=\"{:.1}\" text-anchor=\"end\">{}</text>",
            if v == 0.0 { "axis" } else { "grid" },
            W - RIGHT,
            LEFT - 8.0,
            at + 4.0,
            tick(v, step)
        );
        v += step;
    }
    for i in 0..=4 {
        let t = speed.from + span * f64::from(i) / 4.0;
        let anchor = ["start", "middle", "middle", "middle", "end"][i as usize];
        let _ = write!(
            h,
            "<text class=\"tick\" x=\"{:.1}\" y=\"{:.0}\" text-anchor=\"{anchor}\">{}</text>",
            x(t),
            H - 8.0,
            if span > 36.0 * 3600.0 {
                clock.day(t)
            } else {
                clock.minute(t)
            }
        );
    }
    for (i, s) in shown.iter().enumerate() {
        // A missing value ends the line; a value with gaps on both sides is a dot.
        let mut path = String::new();
        let mut dots = String::new();
        let mut part: Vec<(f64, f64)> = Vec::new();
        let mut finish = |part: &mut Vec<(f64, f64)>| {
            match part[..] {
                [] => {}
                [(x, y)] => {
                    let _ = write!(
                        dots,
                        "<circle class=\"s{}\" cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"3\"/>",
                        i + 1
                    );
                }
                _ => {
                    for (j, (x, y)) in part.iter().enumerate() {
                        let _ = write!(path, "{}{x:.1} {y:.1}", if j == 0 { 'M' } else { 'L' });
                    }
                }
            }
            part.clear();
        };
        for p in &s.points {
            match p.v.filter(|v| v.is_finite()) {
                Some(v) => part.push((x(p.t + speed.bucket_s / 2.0), y(v))),
                None => finish(&mut part),
            }
        }
        finish(&mut part);
        if !path.is_empty() {
            let _ = write!(h, "<path class=\"s{}\" d=\"{path}\"/>", i + 1);
        }
        h.push_str(&dots);
    }
    h.push_str("</svg><p class=\"dim\">Tokens per second. Empty stretches are times without output.</p></section>");
}

fn series_name(s: &Series) -> &str {
    s.model.as_deref().unwrap_or(&s.name)
}

/// 1, 2 or 5 times a power of ten, at least `least`.
fn nice_step(least: f64) -> f64 {
    if !(least.is_finite() && least > 0.0) {
        return 1.0;
    }
    let unit = 10f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0]
        .iter()
        .map(|m| m * unit)
        .find(|s| *s >= least)
        .unwrap_or(10.0 * unit)
}

fn tick(v: f64, step: f64) -> String {
    if step < 1.0 {
        format!("{v:.1}")
    } else {
        thousands(v.round() as u64)
    }
}

fn number(v: Option<f64>, unit: &str) -> String {
    v.map_or("–".into(), |v| format!("{}{unit}", short(v)))
}

fn ms(v: Option<f64>) -> String {
    v.map_or("–".into(), |v| seconds(v / 1000.0))
}

fn seconds(s: f64) -> String {
    if s >= 120.0 {
        duration(s)
    } else if s >= 1.0 {
        format!("{s:.1} s")
    } else {
        format!("{:.0} ms", s * 1000.0)
    }
}

fn duration(s: f64) -> String {
    let s = s.max(0.0).round() as u64;
    match (s / 3600, s / 60 % 60, s % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, s) => format!("{m} min {s} s"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

fn or_dash(s: &str) -> &str {
    if s.is_empty() { "–" } else { s }
}

/// Safe in text and in quoted attributes. Characters that would reorder or hide the text around them are dropped.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => {}
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

/// Turns unix seconds into the PC's own time.
struct Clock {
    offset: UtcOffset,
    name: &'static str,
}

impl Clock {
    fn of(run: &Run) -> Self {
        let local = OffsetDateTime::from_unix_timestamp(run.started as i64)
            .ok()
            .and_then(|t| UtcOffset::local_offset_at(t).ok());
        // Where the system does not say, a call that carries both kinds of time does.
        let offset = local.or_else(|| run.summary.slowest.iter().find_map(offset_of));
        match offset {
            Some(offset) => Self {
                offset,
                name: "local",
            },
            None => Self {
                offset: UtcOffset::UTC,
                name: "UTC",
            },
        }
    }

    fn at(&self, ts: f64) -> OffsetDateTime {
        OffsetDateTime::from_unix_timestamp(ts as i64)
            .unwrap_or(OffsetDateTime::UNIX_EPOCH)
            .checked_to_offset(self.offset)
            .unwrap_or(OffsetDateTime::UNIX_EPOCH)
    }

    fn day(&self, ts: f64) -> String {
        self.at(ts)
            .format(format_description!("[year]-[month]-[day] [hour]:[minute]"))
            .unwrap_or_default()
    }

    fn minute(&self, ts: f64) -> String {
        self.at(ts)
            .format(format_description!("[hour]:[minute]"))
            .unwrap_or_default()
    }
}

fn offset_of(c: &Call) -> Option<UtcOffset> {
    let local = PrimitiveDateTime::parse(
        &c.time,
        format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]"),
    )
    .ok()?;
    let seconds = local.assume_utc().unix_timestamp() - c.ts as i64;
    // Offsets are whole quarters of an hour; the rest is rounding.
    let quarters = (seconds as f64 / 900.0).round() as i32;
    UtcOffset::from_whole_seconds(quarters * 900).ok()
}
