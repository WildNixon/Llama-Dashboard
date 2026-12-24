//! Rules from docs/API.md, "Findings". Pure. No data, no finding.
//!
//! Each rule is written to stay quiet when in doubt: short answers have noisy speeds, the first call after a load is
//! slow, and calls that ran at the same time share the card.
use crate::stats::{self, STEADY_TOKENS, short, thousands};
use dash_types::*;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default)]
pub struct Facts<'a> {
    pub state: Option<&'a State>,
    /// Calls of the last 15 minutes.
    pub calls: &'a [Call],
    /// (model, its own median tokens per second)
    pub medians: &'a [(String, f64)],
    pub system_memory_mib: Option<f64>,
    /// `cache-ram` in force for each loaded model, in MiB. -1 is no limit.
    pub cache_ram_mib: &'a [(String, i64)],
}

/// Windows counts a little shared memory for every program on the card; below this it is not a spill.
const SPILL_MIB: f64 = 300.0;
const LOW_VRAM_MIB: f64 = 300.0;
/// Under this share of its usual speed a model is slow.
const SLOW: f64 = 0.5;
/// A slowdown is judged by this many of the latest calls. The middle of all 15 minutes would hide it until half of
/// them were slow.
const LATEST: usize = 5;
/// Reading a shorter prompt is mostly fixed cost, and reusing it would save next to nothing.
const LONG_PROMPT: u64 = 500;
const NEAR_CONTEXT_PCT: f64 = 90.0;
/// Older builds cannot answer while they read a large piece of prompt, so a short silence is normal.
const SILENT_S: f64 = 10.0;

/// Most serious first.
pub fn findings(f: &Facts) -> Vec<Finding> {
    let mut out = Vec::new();
    if let Some(s) = f.state {
        spill(s, &mut out);
        not_answering(s, &mut out);
        low_vram(s, &mut out);
        watched_sharing(s, &mut out);
    }
    cache_ram(f, &mut out);
    near_context(f, &mut out);

    let mut by_model: BTreeMap<&str, Vec<&Call>> = BTreeMap::new();
    for c in f.calls {
        by_model.entry(&c.model).or_default().push(c);
    }
    for (model, calls) in &by_model {
        rejected(model, calls, &mut out);
        truncated(model, calls, &mut out);
        slow_output(f, model, calls, &mut out);
        slow_prompt(model, calls, &mut out);
        low_reuse(model, calls, &mut out);
    }
    if let Some(s) = f.state {
        for m in &s.models {
            speed_limit_drop(f, m, by_model.get(m.id.as_str()), &mut out);
        }
    }
    // Findings from the readings belong to whoever holds the card.
    let holder = f
        .state
        .and_then(|s| s.lease.holder.as_ref())
        .map(|l| l.project.clone());
    for x in out.iter_mut().filter(|x| x.project.is_none()) {
        x.project = holder.clone();
    }
    out.sort_by_key(|x| std::cmp::Reverse(x.severity));
    out
}

fn finding(
    id: &str,
    severity: Severity,
    model: Option<&str>,
    title: String,
    evidence: String,
    suggestion: impl Into<String>,
) -> Finding {
    Finding {
        id: id.into(),
        severity,
        model: model.map(Into::into),
        project: None,
        title,
        evidence,
        suggestion: suggestion.into(),
    }
}

/// The project, when all of these calls have the same one.
fn project_of(calls: &[&Call]) -> Option<String> {
    let first = calls.first()?.project.clone();
    calls
        .iter()
        .all(|c| c.project == first)
        .then_some(first)
        .flatten()
}

fn times(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

fn spill(s: &State, out: &mut Vec<Finding>) {
    for m in &s.models {
        let Some(shared) = m.vram_shared_mib.filter(|v| *v > SPILL_MIB) else {
            continue;
        };
        let on_card = m.vram_dedicated_mib.map_or(String::new(), |v| {
            format!(" and {} MiB on the card", short(v))
        });
        out.push(finding(
            "spill",
            Severity::Problem,
            Some(&m.id),
            format!("{} does not fully fit on the graphics card", m.id),
            format!("{} MiB of it is in ordinary memory{on_card}.", short(shared)),
            match m.ctx.filter(|c| *c >= 4096) {
                Some(ctx) => format!(
                    "Lower its context from {} to about {} in the model settings, or unload another model.",
                    thousands(ctx),
                    thousands(ctx * 3 / 4 / 256 * 256)
                ),
                None => "Unload another model, or close other programs that use the card.".into(),
            },
        ));
    }
}

fn not_answering(s: &State, out: &mut Vec<Finding>) {
    for m in &s.models {
        // `read_at` 0 means no reading ever worked, so there is no telling for how long it has been silent.
        let read_at = m.stats.as_ref().map_or(0.0, |x| x.read_at);
        let silent = s.time - read_at;
        if m.activity == Some(Activity::NotAnswering) && read_at > 0.0 && silent >= SILENT_S {
            out.push(finding(
                "not_answering",
                Severity::Problem,
                Some(&m.id),
                format!("{} is not answering", m.id),
                format!("Its last answer to a reading was {} s ago.", thousands(silent as u64)),
                "Wait a minute if it is reading a very long prompt. If it stays silent, press Stop and then Start.",
            ));
        }
    }
    // The same silence seen from the server is only news when no model has been named for it.
    let named = out.iter().any(|x| x.id == "not_answering");
    let up = s.server.uptime.unwrap_or(0);
    if !named
        && s.server.phase == Phase::Running
        && s.server.responsive == Some(false)
        && up as f64 >= SILENT_S
    {
        out.push(finding(
            "not_answering",
            Severity::Problem,
            None,
            "The llama server is not answering".into(),
            format!(
                "Its process has been running for {} s, but it did not answer on port {}.",
                thousands(up.max(0) as u64),
                s.server.port
            ),
            "Look at the last lines of the server log. If it stays silent, press Stop and then Start.",
        ));
    }
}

fn low_vram(s: &State, out: &mut Vec<Finding>) {
    if !s.models.iter().any(|m| m.status == "loaded") {
        return;
    }
    for g in s.gpu.iter().flatten() {
        let (Some(used), Some(total)) = (g.used_mib, g.total_mib) else {
            continue;
        };
        let free = total - used;
        if total <= 0.0 || free >= LOW_VRAM_MIB {
            continue;
        }
        out.push(finding(
            "low_vram",
            Severity::Warning,
            None,
            "The graphics card is almost full".into(),
            format!(
                "{} of {} MiB are used, {} MiB are free.",
                short(used),
                short(total),
                short(free.max(0.0))
            ),
            "Close other programs that use the card, such as a browser or a game, or lower the context of a model. \
             A full card makes models spill into ordinary memory, which is much slower.",
        ));
    }
}

fn watched_sharing(s: &State, out: &mut Vec<Finding>) {
    if !s.models.iter().any(|m| m.status == "loaded") {
        return;
    }
    let others: Vec<&Watched> = s.watched.iter().filter(|w| w.up && w.llama).collect();
    if others.is_empty() {
        return;
    }
    let list: Vec<String> = others
        .iter()
        .map(|w| {
            let name = if w.name.is_empty() { &w.group } else { &w.name };
            if name.is_empty() {
                format!("port {}", w.port)
            } else {
                format!("{name} on port {}", w.port)
            }
        })
        .collect();
    out.push(finding(
        "watched_sharing",
        Severity::Warning,
        None,
        "Another model server is using the same graphics card".into(),
        format!(
            "Running besides this one: {} ({}).",
            times(others.len(), "server", "servers"),
            list.join(", ")
        ),
        "Stop the other server if you do not need it now. Both are slower while they share the card.",
    ));
}

fn cache_ram(f: &Facts, out: &mut Vec<Finding>) {
    let Some(memory) = f.system_memory_mib.filter(|m| *m > 0.0) else {
        return;
    };
    let unlimited = f.cache_ram_mib.iter().filter(|c| c.1 < 0).count();
    let sum: i64 = f.cache_ram_mib.iter().map(|c| c.1.max(0)).sum();
    if unlimited == 0 && sum as f64 <= memory / 2.0 {
        return;
    }
    let models = times(f.cache_ram_mib.len(), "loaded model", "loaded models");
    let could = if unlimited > 0 {
        format!("{unlimited} of {models} may keep old prompts without any limit")
    } else {
        format!(
            "{models} may keep up to {} MiB of old prompts",
            thousands(sum as u64)
        )
    };
    out.push(finding(
        "cache_ram",
        Severity::Warning,
        None,
        "Saved prompts could fill the PC's memory".into(),
        format!("{could}. The PC has {} MiB of memory.", short(memory)),
        "Add cache-ram = 2048 to the profile's flags. This limits each model to 2,048 MiB.",
    ));
}

fn near_context(f: &Facts, out: &mut Vec<Finding>) {
    // The fullest point of each model: (percent, used, limit)
    let mut fullest: BTreeMap<&str, (f64, u64, u64)> = BTreeMap::new();
    let mut see = |model, used: u64, limit: u64| {
        if limit == 0 {
            return;
        }
        let pct = used as f64 / limit as f64 * 100.0;
        let best = fullest.entry(model).or_default();
        if pct > best.0 {
            *best = (pct, used, limit);
        }
    };
    for m in f.state.iter().flat_map(|s| &s.models) {
        for slot in m.stats.iter().flat_map(|s| &s.slots).filter(|s| s.busy) {
            see(&m.id, slot.ctx_used, slot.n_ctx);
        }
    }
    // Refused and truncated calls have findings of their own.
    for c in f.calls.iter().filter(|c| c.status == CallStatus::Ok) {
        see(
            &c.model,
            c.prompt_tokens + c.reused_tokens + c.out_tokens,
            c.n_ctx.unwrap_or(0),
        );
    }
    for (model, (pct, used, limit)) in fullest {
        if pct <= NEAR_CONTEXT_PCT {
            continue;
        }
        out.push(finding(
            "near_context",
            Severity::Warning,
            Some(model),
            format!("{model} is close to its context limit"),
            format!(
                "A call used {} of {} tokens ({:.0}%).",
                thousands(used),
                thousands(limit),
                pct.min(100.0)
            ),
            format!(
                "Send shorter prompts, or raise the context in the model settings to about {} if the card has room. \
                 At the limit, answers are cut off or refused.",
                thousands((limit * 3 / 2).div_ceil(1024) * 1024)
            ),
        ));
    }
}

fn rejected(model: &str, calls: &[&Call], out: &mut Vec<Finding>) {
    let refused: Vec<&Call> = with_status(calls, CallStatus::Rejected);
    let failed: Vec<&Call> = with_status(calls, CallStatus::Error);
    let both: Vec<&Call> = refused.iter().chain(&failed).copied().collect();
    let Some(last) = both.iter().max_by(|a, b| a.ts.total_cmp(&b.ts)) else {
        return;
    };
    let reason = last.reason.as_deref().unwrap_or("").trim();
    let lower = reason.to_lowercase();
    let too_long =
        lower.contains("context") || lower.contains("too long") || lower.contains("too large");
    let (title, evidence) = match (refused.len(), failed.len()) {
        (n, 0) => (
            format!("{model} refused {}", times(n, "call", "calls")),
            format!(
                "{n} of the last {} were refused.",
                times(calls.len(), "call", "calls")
            ),
        ),
        (0, n) => (
            format!("{} to {model} failed", times(n, "call", "calls")),
            format!(
                "{n} of the last {} failed.",
                times(calls.len(), "call", "calls")
            ),
        ),
        (r, n) => (
            format!(
                "{} to {model} were refused or failed",
                times(r + n, "call", "calls")
            ),
            format!(
                "Of the last {}, {r} were refused and {n} failed.",
                times(calls.len(), "call", "calls")
            ),
        ),
    };
    let mut x = finding(
        "rejected_calls",
        Severity::Problem,
        Some(model),
        title,
        if reason.is_empty() {
            evidence
        } else {
            format!("{evidence} The last reason: {reason}")
        },
        if too_long {
            match last.n_ctx {
                Some(n) => format!(
                    "Send a shorter prompt, or raise the model's context above {} in the model settings.",
                    thousands(n)
                ),
                None => {
                    "Send a shorter prompt, or raise the model's context in the model settings."
                        .into()
                }
            }
        } else if refused.is_empty() {
            "Look at the server log around that time. If it happens again, unload the model and load it again.".to_string()
        } else {
            "Check the request against the reason above. The program that sent it has to change it."
                .into()
        },
    );
    x.project = project_of(&both);
    out.push(x);
}

fn with_status<'a>(calls: &[&'a Call], s: CallStatus) -> Vec<&'a Call> {
    calls.iter().copied().filter(|c| c.status == s).collect()
}

fn truncated(model: &str, calls: &[&Call], out: &mut Vec<Finding>) {
    let cut = with_status(calls, CallStatus::Truncated);
    let Some(last) = cut.last() else { return };
    let limit = last.n_ctx.map_or(String::new(), |n| {
        format!(" The context holds {} tokens.", thousands(n))
    });
    let mut x = finding(
        "truncated",
        Severity::Problem,
        Some(model),
        format!("Answers from {model} were cut off"),
        format!(
            "{} of the last {} stopped because the context was full.{limit}",
            cut.len(),
            times(calls.len(), "call", "calls")
        ),
        "Raise the model's context in the model settings, or send shorter prompts. The text of these calls is not complete.",
    );
    x.project = project_of(&cut);
    out.push(x);
}

/// Speeds that can be compared with the model's usual one, in order: long enough, and with the card to themselves.
fn steady_speeds(all: &[Call], calls: &[&Call]) -> Vec<f64> {
    let mut steady: Vec<(f64, f64)> = calls
        .iter()
        .filter(|c| c.status == CallStatus::Ok && c.out_tokens >= STEADY_TOKENS)
        .filter(|c| {
            // Only while this one was writing does another call slow it down. The times are rounded, so calls that
            // follow each other closely can seem to overlap a little.
            let start = c.ts - c.gen_s;
            let allowed = (c.gen_s * 0.1).max(0.5);
            !all.iter().any(|o| {
                let shared = o.ts.min(c.ts) - (o.ts - o.total_s).max(start);
                !std::ptr::eq(o, **c) && shared > allowed
            })
        })
        .filter_map(|c| Some((c.ts, stats::output_speed(c)?)))
        .collect();
    steady.sort_by(|a, b| a.0.total_cmp(&b.0));
    steady.into_iter().map(|s| s.1).collect()
}

fn usual(f: &Facts, model: &str) -> Option<f64> {
    f.medians
        .iter()
        .find(|m| m.0 == model)
        .map(|m| m.1)
        .filter(|m| m.is_finite() && *m > 0.0)
}

/// The earlier values, and the latest few.
fn latest<T>(values: &[T]) -> (&[T], &[T]) {
    values.split_at(values.len().saturating_sub(LATEST))
}

/// The median of enough values to mean something.
fn middle_of_some(values: &[f64]) -> Option<f64> {
    stats::percentile(values, 50.0).filter(|_| values.len() >= 3)
}

fn slow_output(f: &Facts, model: &str, calls: &[&Call], out: &mut Vec<Finding>) {
    let Some(usual) = usual(f, model) else { return };
    let speeds = steady_speeds(f.calls, calls);
    let (before, latest) = latest(&speeds);
    // One slow call is often just the first after loading.
    if latest.len() < 3 {
        return;
    }
    // On a new model the slow calls soon are most of all its calls, and its median with them.
    let usual = middle_of_some(before).map_or(usual, |b| b.max(usual));
    let Some(now) = stats::percentile(latest, 50.0).filter(|n| *n < usual * SLOW) else {
        return;
    };
    let mut x = finding(
        "slow_output",
        Severity::Warning,
        Some(model),
        format!("{model} is writing much slower than usual"),
        format!(
            "{} tokens per second over the last {}; its usual speed is {}.",
            short(now),
            times(latest.len(), "call", "calls"),
            short(usual)
        ),
        "Check whether another program is using the graphics card, or whether part of the model has spilled into \
         ordinary memory. If neither, unload the model and load it again.",
    );
    x.project = project_of(calls);
    out.push(x);
}

fn slow_prompt(model: &str, calls: &[&Call], out: &mut Vec<Finding>) {
    let mut long: Vec<&&Call> = calls
        .iter()
        .filter(|c| c.status == CallStatus::Ok && c.source != CallSource::Counter)
        .filter(|c| c.prompt_tokens >= LONG_PROMPT && c.prompt_s > 0.0)
        .collect();
    if long.len() < 3 {
        return;
    }
    long.sort_by(|a, b| a.ts.total_cmp(&b.ts));
    let speeds: Vec<f64> = long
        .iter()
        .map(|c| c.prompt_tokens as f64 / c.prompt_s)
        .collect();
    let (before, now) = latest(&speeds);
    let waits: Vec<f64> = latest(&long).1.iter().map(|c| c.prompt_s).collect();
    let (Some(speed), Some(wait)) = (
        stats::percentile(now, 50.0),
        stats::percentile(&waits, 50.0),
    ) else {
        return;
    };
    // A card reads many hundreds of tokens a second. Slower only matters when somebody has to wait for it.
    let slow = speed < 200.0 && wait >= 5.0;
    let earlier = middle_of_some(before).filter(|b| speed < b * SLOW && wait >= 1.0);
    if !slow && earlier.is_none() {
        return;
    }
    let was = earlier.map_or(String::new(), |b| {
        format!(" Before that it was {}.", short(b))
    });
    let mut x = finding(
        "slow_prompt",
        Severity::Warning,
        Some(model),
        format!("{model} takes long to read its prompts"),
        format!(
            "{} tokens per second, so a prompt took {} s before the first word (the last {} with 500 tokens or more).{was}",
            short(speed),
            short(wait),
            times(now.len(), "call", "calls")
        ),
        "Check that the whole model is on the graphics card: remove any gpu-layers limit from its flags, and lower the \
         context if it has spilled.",
    );
    x.project = project_of(calls);
    out.push(x);
}

fn low_reuse(model: &str, calls: &[&Call], out: &mut Vec<Finding>) {
    let known: Vec<&Call> = calls
        .iter()
        .copied()
        .filter(|c| stats::knows_reuse(c))
        .collect();
    if known.len() < 10 {
        return;
    }
    let new: u64 = known.iter().map(|c| c.prompt_tokens).sum();
    let reused: u64 = known.iter().map(|c| c.reused_tokens).sum();
    let size = (new + reused) / known.len() as u64;
    let Some(pct) = stats::reuse_pct(new, reused) else {
        return;
    };
    if pct >= 10.0 || size < LONG_PROMPT {
        return;
    }
    let mut x = finding(
        "low_reuse",
        Severity::Info,
        Some(model),
        format!("{model} reads nearly every prompt from the start"),
        format!(
            "Only {} of {} prompt tokens were reused ({pct:.0}%), in {}.",
            thousands(reused),
            thousands(new + reused),
            times(known.len(), "call", "calls")
        ),
        "If the prompts share fixed instructions, put them first, word for word the same each time, and put the text \
         that changes last.",
    );
    x.project = project_of(&known);
    out.push(x);
}

fn speed_limit_drop(f: &Facts, m: &Model, calls: Option<&Vec<&Call>>, out: &mut Vec<Finding>) {
    let (Some(limit), Some(usual), Some(calls)) = (
        m.speed.as_ref().map(|s| s.limit_tps).filter(|l| *l > 0.0),
        usual(f, &m.id),
        calls,
    ) else {
        return;
    };
    let speeds = steady_speeds(f.calls, calls);
    // The last two both: one slow call alone can be the first after loading.
    let [.., before, last] = speeds[..] else {
        return;
    };
    if before.max(last) >= usual * SLOW {
        return;
    }
    let mut x = finding(
        "speed_limit_drop",
        Severity::Warning,
        Some(&m.id),
        format!("{} fell far below what the card can do", m.id),
        format!(
            "The last calls reached {:.0}% of the card's memory-speed limit of about {} tokens per second. It is \
             usually {:.0}%.",
            before.max(last) / limit * 100.0,
            short(limit),
            usual / limit * 100.0
        ),
        "The most likely cause is that part of the model no longer fits on the card. Unload other models or lower \
         the context, then try again.",
    );
    x.project = project_of(calls);
    out.push(x);
}

/// Card bandwidth divided by the model's size on the card. None without both, and for models that read only part of themselves for each token (mixture of experts, Gemma's E2B and E4B).
///
/// Also none before the first call, and when the model was faster than the "limit": then the limit does not hold for it.
pub fn speed_limit(
    bandwidth_gbs: Option<f64>,
    model_path: &str,
    size: Option<u64>,
    last_tps: f64,
) -> Option<SpeedLimit> {
    let bandwidth = bandwidth_gbs.filter(|b| b.is_finite() && *b > 0.0)?;
    let size = size.filter(|s| *s > 0)?;
    if !(last_tps.is_finite() && last_tps > 0.0) || reads_only_part(model_path) {
        return None;
    }
    let limit_tps = bandwidth * 1e9 / size as f64;
    let percent = last_tps / limit_tps * 100.0;
    (percent <= 105.0).then_some(SpeedLimit {
        limit_tps,
        last_tps,
        percent,
    })
}

/// Goes by the file name, which is all there is to go by here.
fn reads_only_part(path: &str) -> bool {
    const FAMILIES: &[&str] = &[
        "moe",
        "mixtral",
        "gpt-oss",
        "gemma-3n",
        "deepseek-v2",
        "deepseek-v3",
        "deepseek-r1",
        "llama-4-",
        "qwen3-next",
        "qwen3-coder-next",
        "kimi-k2",
        "glm-4.5",
        "glm-4.6",
        "dbrx",
        "grok",
    ];
    let name = path
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
        .to_lowercase();
    if name.contains("deepseek-r1-distill") {
        return false;
    }
    FAMILIES.iter().any(|f| name.contains(f)) || name.split(['-', '_', '.', ' ']).any(partial_size)
}

/// Size words of such models: `e4b` (part of the layers' data), `a3b` (active experts), `8x7b` (experts).
fn partial_size(word: &str) -> bool {
    let Some(rest) = word.strip_suffix('b') else {
        return false;
    };
    let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    rest.strip_prefix(['e', 'a']).is_some_and(number)
        || rest
            .split_once('x')
            .is_some_and(|(n, size)| number(n) && number(size))
}

/// One sentence on where fixed text should go, from a model's reuse figures.
pub fn reuse_advice(m: &ModelSummary) -> String {
    let Some(pct) = stats::reuse_pct(m.prompt_tokens, m.reused_tokens) else {
        return "No prompts yet, so there is nothing to say about reuse.".into();
    };
    if m.calls < 5 {
        return format!(
            "Only {} so far, which is too few to judge reuse.",
            times(m.calls as usize, "call", "calls")
        );
    }
    let size = (m.prompt_tokens + m.reused_tokens) / m.calls;
    if pct >= 60.0 {
        format!(
            "{pct:.0}% of the prompt text was reused, so the fixed text is in a good place; keep it first and unchanged."
        )
    } else if size < 300 {
        format!(
            "The prompts are short (about {size} tokens), so reusing more of them would save almost no time."
        )
    } else if pct >= 20.0 {
        format!(
            "{pct:.0}% of the prompt text was reused; move anything that changes, such as dates, names or numbers, below the fixed instructions to reuse more."
        )
    } else {
        format!(
            "Only {pct:.0}% of the prompt text was reused; put fixed instructions first, word for word the same in every call, and the text that changes last."
        )
    }
}
