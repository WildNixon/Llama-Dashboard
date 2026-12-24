//! What to test and what the numbers mean. Pure; dash-core does the measuring.
use crate::stats::{self, short, thousands};
use anyhow::{anyhow, bail};
use dash_types::*;

/// A change must be at least this much faster.
const WORTH: f64 = 1.05;
/// Shared memory below this is what Windows counts for any program on the card, not a spill.
const SPILL_MIB: f64 = 300.0;
const CACHE_TYPES: &[&str] = &[
    "f32", "f16", "bf16", "q8_0", "q5_1", "q5_0", "q4_1", "q4_0", "iq4_nl",
];
/// The names llama-server knows for one setting; the first is the one written.
const CACHE_K: &[&str] = &["cache-type-k", "ctk"];
const CACHE_V: &[&str] = &["cache-type-v", "ctv"];
const SPEC: &[&str] = &["spec-type"];

/// The llama-server flags a speed test may change besides the settings above: how it computes and what it keeps in memory.
/// None of them names a file or an address. Older names are here for older builds.
const FLAGS: &str = "
    b batch-size ub ubatch-size cb cont-batching no-cont-batching fa flash-attn
    t threads tb threads-batch cpu-mask cpu-range cpu-strict prio poll cpu-mask-batch cpu-range-batch cpu-strict-batch prio-batch poll-batch numa threads-http
    ngl gpu-layers n-gpu-layers cmoe cpu-moe ncmoe n-cpu-moe ncffn n-cpu-ffn moe-cache-mib moe-cache-cpu-share moe-cache-fit
    dev device sm split-mode ts tensor-split mg main-gpu ot override-tensor op-offload no-op-offload repack no-repack nr
    kvo kv-offload nkvo no-kv-offload kvu kv-unified no-kv-unified no-kvu kv-unified-per-slot kv-unified-preempt no-kv-unified-preempt swa-full
    cram cache-ram cache-reuse cache-prompt no-cache-prompt cache-idle-slots no-cache-idle-slots ctxcp ctx-checkpoints swa-checkpoints cms checkpoint-min-step sps slot-prompt-similarity defrag-thold dt
    mlock mmap no-mmap dio direct-io ndio no-direct-io lzm lazy-mode context-shift no-context-shift warmup no-warmup mmproj-offload no-mmproj-offload
    spec-type spec-default spec-draft-n-max spec-draft-n-min spec-draft-n-ubatch spec-draft-p-split draft-p-split spec-draft-p-min draft-p-min spec-draft-sampling spec-draft-backend-sampling no-spec-draft-backend-sampling
    spec-draft-ngl ngld gpu-layers-draft n-gpu-layers-draft spec-draft-device devd device-draft spec-draft-threads td threads-draft spec-draft-threads-batch tbd threads-batch-draft spec-draft-type-k ctkd cache-type-k-draft spec-draft-type-v ctvd cache-type-v-draft spec-draft-cpu-moe cpu-moe-draft spec-draft-n-cpu-moe n-cpu-moe-draft spec-draft-override-tensor otd override-tensor-draft
    spec-ngram-mod-n-min spec-ngram-mod-n-max spec-ngram-mod-n-match spec-ngram-simple-size-n spec-ngram-simple-size-m spec-ngram-simple-min-hits spec-ngram-map-k-size-n spec-ngram-map-k-size-m spec-ngram-map-k-min-hits spec-ngram-map-k4v-size-n spec-ngram-map-k4v-size-m spec-ngram-map-k4v-min-hits
    draft draft-n draft-max draft-min draft-n-min
";

/// The default tests for a model as the profile has it: always the same four, each with the reason why it cannot be
/// measured, if there is one. Nobody should have to wonder where a setting went.
pub fn default_tests(m: &ProfileModel) -> Vec<(BenchChange, Option<String>)> {
    let test = |setting: &str, value: String, why_not: Option<String>| {
        let setting = setting.into();
        (BenchChange { setting, value }, why_not)
    };
    let already = |yes: bool| yes.then(|| "the profile has this already.".to_string());
    // Rounded down to 256, as llama.cpp would round up. Below 1,024 the test prompts no longer fit.
    let smaller = m.ctx.map(|c| c * 3 / 4 / 256 * 256);
    let ctx = match (m.ctx, smaller) {
        (_, Some(c)) if c >= 1024 => test("ctx", c.to_string(), None),
        (Some(now), Some(c)) => test(
            "ctx",
            c.to_string(),
            Some(format!(
                "the context is {} tokens, and the test prompts do not fit in less.",
                thousands(now)
            )),
        ),
        _ => test(
            "ctx",
            "75%".into(),
            Some("neither the profile nor models.ini says how large the context is.".into()),
        ),
    };
    let small_cache = [CACHE_K, CACHE_V]
        .iter()
        .all(|names| flag(m, names) == Some("q8_0"));
    vec![
        ctx,
        test("cache-type", "q8_0".into(), already(small_cache)),
        test(
            "spec-type",
            "ngram-mod".into(),
            already(flag(m, SPEC) == Some("ngram-mod")),
        ),
        test("slots", "2".into(), already(m.slots == Some(2))),
    ]
}

/// Whether llama-server has a flag of this name, as far as this list goes.
pub fn is_flag(name: &str) -> bool {
    FLAGS.split_whitespace().any(|f| f == name) || [CACHE_K, CACHE_V].concat().contains(&name)
}

fn flag<'a>(m: &'a ProfileModel, names: &[&str]) -> Option<&'a str> {
    names.iter().find_map(|n| m.flags.get(*n)).map(|v| v.trim())
}

fn set_flag(m: &mut ProfileModel, names: &[&str], value: &str) {
    for name in names {
        m.flags.remove(*name);
    }
    m.flags.insert(names[0].into(), value.into());
}

/// The model with one change applied. Setting names: `ctx`, `slots`, `cache-type`, or a flag from `FLAGS`.
pub fn apply(m: &ProfileModel, c: &BenchChange) -> anyhow::Result<ProfileModel> {
    let setting = c.setting.trim().trim_start_matches('-');
    let value = c.value.trim();
    let mut out = m.clone();
    match setting {
        "ctx" => {
            let n: u64 = value.parse().map_err(|_| {
                anyhow!("The context must be a whole number of tokens, not \"{value}\".")
            })?;
            if n < 256 {
                bail!("A context of {n} tokens is too small to test. Use 256 or more.");
            }
            out.ctx = Some(n);
        }
        "slots" => {
            let n = value.parse().ok().filter(|n| (1..=64).contains(n));
            out.slots = Some(n.ok_or_else(|| {
                anyhow!("The number of slots must be from 1 to 64, not \"{value}\".")
            })?);
        }
        "cache-type" | "cache-type-k" | "ctk" | "cache-type-v" | "ctv" => {
            let kind = value.to_lowercase();
            if !CACHE_TYPES.contains(&kind.as_str()) {
                bail!(
                    "\"{value}\" is not a cache type. Use one of: {}.",
                    CACHE_TYPES.join(", ")
                );
            }
            if !matches!(setting, "cache-type-v" | "ctv") {
                set_flag(&mut out, CACHE_K, &kind);
            }
            if !matches!(setting, "cache-type-k" | "ctk") {
                set_flag(&mut out, CACHE_V, &kind);
            }
        }
        "ctx-size" | "c" => bail!("Use \"ctx\" for the context. It is the size of each slot."),
        "parallel" | "np" => bail!("Use \"slots\" for the number of slots."),
        _ => {
            if !FLAGS.split_whitespace().any(|f| f == setting) {
                bail!(
                    "\"{}\" cannot be tested. A speed test changes flags for speed and memory only, for example \"batch-size\" or \"threads\". Put any other flag into the profile.",
                    c.setting
                );
            }
            if value.is_empty() || value.chars().any(char::is_control) {
                bail!(
                    "Give a value for \"{setting}\", on one line. For a flag without a value, use \"true\"."
                );
            }
            out.flags.insert(setting.into(), value.into());
        }
    }
    Ok(out)
}

/// Median, lowest and highest. The caller has already dropped the warm-up.
pub fn summarise(change: Option<BenchChange>, tps: &[f64], ttft_ms: &[f64]) -> BenchResult {
    let good: Vec<f64> = tps
        .iter()
        .copied()
        .filter(|t| t.is_finite() && *t > 0.0)
        .collect();
    BenchResult {
        change,
        samples: good.len() as u32,
        tps: stats::median(&good),
        tps_low: good.iter().copied().reduce(f64::min),
        tps_high: good.iter().copied().reduce(f64::max),
        ttft_ms: stats::median(ttft_ms),
        ..Default::default()
    }
}

/// Advice and recommendation, by the rule in docs/API.md. The first result is the baseline.
///
/// A change is recommended when its lowest sample beats the baseline's highest and it is at least 5% faster, or when it
/// removes a spill without being slower.
pub fn decide(results: &[BenchResult]) -> (String, Option<BenchChange>) {
    const KEEP: &str = "Keep the current settings.";
    let measured = |r: &BenchResult| r.error.is_none().then_some(()).and(r.tps);
    let Some(base) = results.first() else {
        return (format!("{KEEP} Nothing was measured."), None);
    };
    let Some(base_tps) = measured(base) else {
        let why = base.error.as_deref().unwrap_or("it wrote no text");
        return (
            format!(
                "{KEEP} They could not be measured, so there is nothing to compare with: {why}"
            ),
            None,
        );
    };

    let faster = |r: &BenchResult| {
        let clear = r
            .tps_low
            .zip(base.tps_high)
            .is_some_and(|(low, high)| low > high);
        clear && measured(r).is_some_and(|t| t >= base_tps * WORTH)
    };
    let unspills = |r: &BenchResult| {
        let gone = base
            .spill_mib
            .zip(r.spill_mib)
            .is_some_and(|(b, r)| b > SPILL_MIB && r <= SPILL_MIB);
        gone && measured(r).is_some_and(|t| t * WORTH >= base_tps)
    };
    let mut good: Vec<(&BenchResult, &BenchChange, f64)> = results[1..]
        .iter()
        .filter(|r| faster(r) || unspills(r))
        .filter_map(|r| Some((r, r.change.as_ref()?, measured(r)?)))
        .collect();
    good.sort_by(|a, b| b.2.total_cmp(&a.2));
    // Among about equally fast ones, take one that leaves the text alone.
    let fastest = good.first().map_or(0.0, |g| g.2);
    let best = good
        .iter()
        .find(|g| g.0.same_output == Some(true) && g.2 * WORTH >= fastest)
        .or(good.first());

    let now = format!(
        "The current settings give {} tokens per second",
        short(base_tps)
    );
    let mut advice;
    if let Some((r, change, tps)) = best {
        advice = format!(
            "Try {}: {} tokens per second instead of {} ({}).",
            describe(change),
            short(*tps),
            short(base_tps),
            percent(*tps, base_tps)
        );
        if let (true, Some(was), Some(is)) = (unspills(r), base.spill_mib, r.spill_mib) {
            advice += &format!(
                " It also takes the model back onto the card: {} MiB in ordinary memory instead of {}.",
                short(is),
                short(was)
            );
        }
        match r.same_output {
            Some(true) => advice += " The text was the same.",
            Some(false) => advice += " The text was different, so read the text first.",
            None => advice += " The text was not compared, so read the text first.",
        }
        if change.setting == "ctx" {
            advice += " Check first that your longest call fits.";
        }
    } else {
        advice = format!("{KEEP} {now}, and no change was clearly better.");
    }

    let rest: Vec<String> = results[1..]
        .iter()
        .filter(|r| best.is_none_or(|b| !std::ptr::eq(b.0, *r)))
        .filter_map(|r| {
            let name = describe(r.change.as_ref()?);
            Some(match (measured(r), &r.error) {
                (Some(t), _) => format!("{name}: {} ({})", short(t), percent(t, base_tps)),
                (None, Some(e)) => format!("{name}: not measured, {}", e.trim_end_matches('.')),
                (None, None) => format!("{name}: no text"),
            })
        })
        .collect();
    if !rest.is_empty() {
        advice += &format!(" Also tested, in tokens per second: {}.", rest.join("; "));
    }
    // Speed is for each call, so two slots look slower even when they get more done.
    let more = results[1..].iter().find_map(|r| {
        let c = r.change.as_ref().filter(|c| c.setting == "slots")?;
        let total = r.total_tps.filter(|_| r.error.is_none())?;
        let before = base.total_tps.unwrap_or(base_tps);
        (total >= before * WORTH).then_some((c, total, before))
    });
    if let Some((c, total, before)) = more {
        advice += &format!(
            " With {}, all calls together reach {} instead of {}: useful only if your project sends several calls at once.",
            describe(c),
            short(total),
            short(before)
        );
    }
    (advice, best.map(|b| b.1.clone()))
}

fn percent(new: f64, old: f64) -> String {
    let p = (new / old - 1.0) * 100.0;
    if p.abs() < 0.5 {
        "the same".into()
    } else {
        format!("{p:+.0}%")
    }
}

fn describe(c: &BenchChange) -> String {
    match c.setting.as_str() {
        "ctx" => match c.value.parse() {
            Ok(n) => format!("a context of {}", thousands(n)),
            Err(_) => format!("a context of {}", c.value),
        },
        "slots" if c.value == "1" => "1 slot".into(),
        "slots" => format!("{} slots", c.value),
        "cache-type" => format!("compressed context memory (cache-type {})", c.value),
        s => format!("{s} = {}", c.value),
    }
}

/// Fixed prompts: one short, one that quotes a long text back.
pub fn prompts() -> Vec<String> {
    const STORY: &str = "The lighthouse keeper counted the steps every evening, although he had never found a different \
number. There were two hundred and twelve, and the one near the top that creaked was the hundred and ninety-eighth. He \
carried a can of oil in his left hand and a folded newspaper under his arm, and he stopped twice to look out of the narrow \
windows. From the first he could see the harbour, where the fishing boats lay in a row with their names turned to the \
wall. From the second he could see only water.

On the third of March a letter came. It said that the lamp would be replaced by an electric one before the summer, that \
nobody would need to carry oil any longer, and that he was thanked for thirty-one years of service. He read it at the \
kitchen table, folded it along its old creases and put it in the drawer with the string and the candles. Then he went up, \
because it was nearly dark.

His sister wrote from the town that he could have the room above the shop. It was dry, she said, and the street was quiet \
after nine. He answered that he would think about it. He thought about it on the stairs, forty steps at a time, and each \
time he reached the lamp he had come to a different answer.

In May two men arrived with a cart, a long cable and a box packed in straw. They were polite and quick. By the afternoon \
the new lamp stood where the old one had been, and one of them showed him the switch, which was at the bottom, beside the \
door. That evening he pressed it and saw the light sweep over the water without him. He waited a while. Then he took the \
empty can in his left hand and the newspaper under his arm, and went up to see whether the step still creaked.";
    vec![
        "Explain in three short paragraphs why the sky is blue during the day and red at sunset."
            .into(),
        format!(
            "Copy the following text exactly, word for word, and add nothing.\n\n{STORY}\n\nThe text again:\n\n"
        ),
    ]
}
