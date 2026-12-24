//! Two runs side by side, and whether that comparison means anything.
use super::Store;
use super::runs::no_run;
use crate::stats::{self, short, thousands};
use anyhow::Context;
use dash_types::*;
use std::collections::BTreeSet;

/// Below this many calls the middle one is mostly chance.
const FEW_CALLS: usize = 5;
/// Differences smaller than this are not called better.
const SAME_PCT: f64 = 5.0;

#[derive(Clone, Copy, PartialEq)]
enum Good {
    High,
    Low,
    /// Describes the work, not how well it went.
    Neither,
}

/// What the notes and the speed rows need beyond the summaries.
struct Facts {
    speeds: usize,
    first_tokens: usize,
    exact_first_token: usize,
    middle_prompt: Option<f64>,
}

impl Store {
    pub fn compare(&self, a: i64, b: i64) -> anyhow::Result<Compare> {
        let one = |id| -> anyhow::Result<(Run, Facts)> {
            let run = self.run(id)?.with_context(|| no_run(id))?;
            let calls = self.run_calls(id, 0)?;
            Ok((run, facts(&calls)))
        };
        let ((a, fa), (b, fb)) = (one(a)?, one(b)?);
        Ok(Compare {
            ok: true,
            rows: rows(&a, &fa, &b, &fb),
            notes: notes(&a, &fa, &b, &fb),
            a,
            b,
        })
    }
}

fn facts(calls: &[Call]) -> Facts {
    let worked: Vec<&Call> = calls.iter().filter(|c| stats::counts(c)).collect();
    let prompts: Vec<f64> = worked
        .iter()
        .map(|c| (c.prompt_tokens + c.reused_tokens) as f64)
        .collect();
    Facts {
        speeds: worked
            .iter()
            .filter(|c| stats::output_speed(c).is_some())
            .count(),
        first_tokens: worked.iter().filter(|c| c.ttft_ms.is_some()).count(),
        exact_first_token: worked
            .iter()
            .filter(|c| c.ttft_ms.is_some() && c.ttft_exact)
            .count(),
        middle_prompt: stats::percentile(&prompts, 50.0),
    }
}

fn rows(a: &Run, fa: &Facts, b: &Run, fb: &Facts) -> Vec<CompareRow> {
    let (x, y) = (&a.summary, &b.summary);
    let speeds = fa.speeds.min(fb.speeds) >= FEW_CALLS;
    let firsts = fa.first_tokens.min(fb.first_tokens) >= FEW_CALLS;
    let calls = x.calls.min(y.calls) >= FEW_CALLS as u64;
    let bad = |s: &RunSummary| {
        let n = s.rejected + s.errors + s.truncated;
        (s.calls > 0).then_some(n as f64 / s.calls as f64 * 100.0)
    };
    let reuse = |s: &RunSummary| stats::reuse_pct(s.prompt_tokens, s.reused_tokens);
    let count = |n: u64| Some(n as f64);

    // The last number is the smallest difference worth a verdict, in the row's own unit.
    let mut out = vec![
        row(
            "Calls",
            "calls",
            count(x.calls),
            count(y.calls),
            Good::Neither,
            0.0,
        ),
        row(
            "Output speed, middle call",
            "tok/s",
            x.tps_p50,
            y.tps_p50,
            if speeds { Good::High } else { Good::Neither },
            0.0,
        ),
    ];
    let shared: Vec<(&ModelSummary, &ModelSummary)> = x
        .by_model
        .iter()
        .filter_map(|m| Some((m, y.by_model.iter().find(|n| n.model == m.model)?)))
        .collect();
    if x.by_model.len() > 1 || y.by_model.len() > 1 {
        for (m, n) in shared {
            let enough = m.calls.min(n.calls) >= FEW_CALLS as u64;
            out.push(row(
                &format!("Output speed, {}", m.model),
                "tok/s",
                m.tps_p50,
                n.tps_p50,
                if enough { Good::High } else { Good::Neither },
                0.0,
            ));
        }
    }
    let first = if firsts { Good::Low } else { Good::Neither };
    let share = |good| if calls { good } else { Good::Neither };
    out.extend([
        row(
            "First token, middle call",
            "ms",
            x.ttft_p50_ms,
            y.ttft_p50_ms,
            first,
            0.0,
        ),
        row(
            "First token, slowest 5%",
            "ms",
            x.ttft_p95_ms,
            y.ttft_p95_ms,
            first,
            0.0,
        ),
        row(
            "Prompt reused",
            "%",
            reuse(x),
            reuse(y),
            share(Good::High),
            2.0,
        ),
        row(
            "Calls refused, failed or cut short",
            "%",
            bad(x),
            bad(y),
            share(Good::Low),
            1.0,
        ),
        row(
            "Tokens written",
            "tokens",
            count(x.out_tokens),
            count(y.out_tokens),
            Good::Neither,
            0.0,
        ),
        row(
            "Card memory, highest",
            "MiB",
            x.vram_peak_mib,
            y.vram_peak_mib,
            Good::Neither,
            0.0,
        ),
        row(
            "Spilled to system memory, highest",
            "MiB",
            x.spill_peak_mib,
            y.spill_peak_mib,
            Good::Low,
            100.0,
        ),
        row(
            "Restarts",
            "restarts",
            count(x.restarts.into()),
            count(y.restarts.into()),
            Good::Low,
            0.0,
        ),
    ]);
    out
}

fn row(
    label: &str,
    unit: &str,
    a: Option<f64>,
    b: Option<f64>,
    good: Good,
    least: f64,
) -> CompareRow {
    let pair = a.zip(b);
    let change_pct = pair
        .filter(|(a, _)| *a != 0.0)
        .map(|(a, b)| (b - a) / a * 100.0);
    let better = pair.and_then(|(a, b)| {
        // From 0 there is no percentage, but any real difference counts.
        let clear = (b - a).abs() > least && change_pct.is_none_or(|c| c.abs() >= SAME_PCT);
        if a == b || !clear || good == Good::Neither {
            return None;
        }
        Some(
            if (b > a) == (good == Good::High) {
                "b"
            } else {
                "a"
            }
            .to_string(),
        )
    });
    CompareRow {
        label: label.into(),
        a,
        b,
        unit: unit.into(),
        change_pct,
        better,
    }
}

fn notes(a: &Run, fa: &Facts, b: &Run, fb: &Facts) -> Vec<String> {
    let mut notes = Vec::new();
    for (name, run) in [("A", a), ("B", b)] {
        let n = run.summary.calls;
        if n < FEW_CALLS as u64 {
            notes.push(format!(
                "Run {name} has only {n} call{}. With fewer than {FEW_CALLS}, a difference in speed can be chance.",
                if n == 1 { "" } else { "s" }
            ));
        }
        let unknown = run.summary.unknown_tokens;
        if unknown > 0 {
            notes.push(format!(
                "{unknown} of the calls of run {name} broke off, so their tokens are not known and not in its numbers."
            ));
        }
        if run.ended.is_none() {
            notes.push(format!(
                "Run {name} is not over yet, so its numbers will still change."
            ));
        }
    }
    let models = |r: &Run| -> BTreeSet<String> {
        r.summary.by_model.iter().map(|m| m.model.clone()).collect()
    };
    let (ma, mb) = (models(a), models(b));
    if ma != mb && !ma.is_empty() && !mb.is_empty() {
        let list = |m: BTreeSet<String>| m.into_iter().collect::<Vec<_>>().join(", ");
        notes.push(format!(
            "The runs used different models (A: {}; B: {}), so a difference is not only the settings.",
            list(ma),
            list(mb)
        ));
    }
    if let (Some(pa), Some(pb)) = (fa.middle_prompt, fb.middle_prompt)
        && pa.max(pb) >= 200.0
        && pa.max(pb) > 2.0 * pa.min(pb)
    {
        notes.push(format!(
            "The prompts were very different in size: {} tokens in the middle call of A, {} in B. Longer prompts make \
             both the first token and the output slower.",
            short(pa),
            short(pb)
        ));
    }
    if fa.first_tokens > 0
        && fb.first_tokens > 0
        && (fa.exact_first_token * 2 > fa.first_tokens)
            != (fb.exact_first_token * 2 > fb.first_tokens)
    {
        notes.push(
            "First-token times were measured in two ways: through the gateway in one run (waiting included), from the \
             server log in the other (waiting not included). Do not compare them."
                .into(),
        );
    }
    if a.engine != b.engine {
        notes.push(format!(
            "The runs used different engines: {} and {}.",
            a.engine, b.engine
        ));
    }
    notes.extend(setting_changes(a, b));
    notes
}

fn setting_changes(a: &Run, b: &Run) -> Option<String> {
    const SHOWN: usize = 8;
    let keys: BTreeSet<&String> = a.settings.keys().chain(b.settings.keys()).collect();
    let changed: Vec<String> = keys
        .into_iter()
        .filter(|k| a.settings.get(*k) != b.settings.get(*k))
        .map(|k| {
            let v = |r: &Run| r.settings.get(k).map_or("not set".into(), |v| v.clone());
            format!("{k} {} → {}", v(a), v(b))
        })
        .collect();
    if changed.is_empty() {
        return None;
    }
    let more = changed.len().saturating_sub(SHOWN);
    let mut text = changed[..changed.len().min(SHOWN)].join("; ");
    if more > 0 {
        text += &format!("; and {} more", thousands(more as u64));
    }
    Some(if changed.len() == 1 {
        format!("One setting differs (A → B): {text}.")
    } else {
        format!(
            "The settings differ (A → B): {text}. With several changes at once, you cannot tell which one made the difference."
        )
    })
}
