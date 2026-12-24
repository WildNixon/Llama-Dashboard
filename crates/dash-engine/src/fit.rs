//! Memory estimates from `llama-fit-params -fitp on`, which reads the file's header and loads nothing onto the card.
use anyhow::{Context, Result, bail};
use dash_types::{Fit, FitModel, ProfileModel};
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

const LIMIT: Duration = Duration::from_secs(60);

/// Flags that change how much memory is used and that this tool knows. It stops at any other server flag.
const MEMORY_FLAGS: &[&str] = &[
    "b",
    "batch-size",
    "cache-type-k",
    "cache-type-v",
    "cmoe",
    "cpu-moe",
    "ctk",
    "ctv",
    "dev",
    "device",
    "fa",
    "flash-attn",
    "gpu-layers",
    "main-gpu",
    "mg",
    "n-cpu-moe",
    "n-gpu-layers",
    "ncmoe",
    "ngl",
    "nkvo",
    "no-kv-offload",
    "ot",
    "override-tensor",
    "sm",
    "split-mode",
    "swa-full",
    "tensor-split",
    "ts",
    "ub",
    "ubatch-size",
];
const SWITCHES: &[&str] = &["cmoe", "cpu-moe", "nkvo", "no-kv-offload", "swa-full"];

/// `llama-fit-params` beside a llama-server.
pub fn beside(server_exe: &Path) -> PathBuf {
    let mut path = server_exe.with_file_name("llama-fit-params");
    if let Some(extension) = server_exe
        .extension()
        .filter(|e| e.eq_ignore_ascii_case("exe"))
    {
        path.set_extension(extension);
    }
    path
}

/// Runs it for one model, with a time limit of 60 s. Failures come back in `FitModel::error`.
pub async fn estimate(
    exe: &Path,
    model_path: &Path,
    id: &str,
    m: &ProfileModel,
    gpu_layers: i64,
) -> FitModel {
    let args = arguments(model_path, m, gpu_layers);
    let mut out = FitModel {
        id: id.to_string(),
        ..FitModel::default()
    };
    match run(exe, &args, LIMIT).await.and_then(|text| parse(&text)) {
        Ok((model, context, compute)) => {
            out.model_mib = model;
            out.context_mib = context;
            out.compute_mib = compute;
            out.total_mib = model + context + compute;
        }
        Err(e) => out.error = Some(format!("{e:#}")),
    }
    out
}

/// Everything that decides the estimate, as the tool is given it.
pub fn arguments(model_path: &Path, m: &ProfileModel, gpu_layers: i64) -> Vec<String> {
    let mut args = vec!["-m".into(), model_path.display().to_string()];
    args.extend(["-ngl".into(), gpu_layers.to_string()]);
    let slots = m.slots.filter(|n| *n > 0);
    if let Some(ctx) = m.ctx.filter(|n| *n > 0) {
        let total = ctx.saturating_mul(u64::from(slots.unwrap_or(1)));
        args.extend(["-c".into(), total.to_string()]);
    }
    if let Some(slots) = slots {
        args.extend(["-np".into(), slots.to_string()]);
    }
    for (key, value) in &m.flags {
        let key = key.trim_start_matches('-');
        if !MEMORY_FLAGS.contains(&key) {
            continue;
        }
        // All short names here have at most five letters, and all long ones more.
        let dashes = if key.len() <= 5 { "-" } else { "--" };
        let flag = format!("{dashes}{key}");
        if !SWITCHES.contains(&key) {
            args.extend([flag, value.clone()]);
        } else if !matches!(value.as_str(), "false" | "0" | "off") {
            args.push(flag);
        }
    }
    args.extend(["-fitp".into(), "on".into()]);
    args
}

async fn run(exe: &Path, args: &[String], limit: Duration) -> Result<String> {
    let mut command = tokio::process::Command::new(exe);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let shown = exe.display();
    let started = command.output();
    let output = tokio::time::timeout(limit, started)
        .await
        .with_context(|| {
            format!(
                "llama-fit-params gave no answer within {} s",
                limit.as_secs()
            )
        })?
        .with_context(|| {
            format!("cannot start {shown}. It comes with llama.cpp; keep it beside llama-server")
        })?;
    if !output.status.success() {
        bail!(
            "llama-fit-params failed: {}",
            why(&String::from_utf8_lossy(&output.stderr))
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// The first error line without its clock and function name.
fn why(stderr: &str) -> String {
    let errors = stderr.lines().find_map(|line| {
        let (_, text) = line.split_once(" E ").or(line.split_once("error: "))?;
        Some(text.trim())
    });
    let last = stderr.lines().map(str::trim).rfind(|l| !l.is_empty());
    let text = errors.or(last).unwrap_or("it gave no reason");
    text.chars().take(300).collect()
}

/// (model, context, compute) in MiB on the cards together. Lines are `<device> <model> <context> <compute>`; `Host` is
/// the PC's own memory and counts only when there is no card.
pub fn parse(output: &str) -> Result<(f64, f64, f64)> {
    let mut card = None;
    let mut host = None;
    for line in output.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [device @ .., model, context, compute] = words.as_slice() else {
            continue;
        };
        let number = |s: &str| s.parse::<f64>().ok().filter(|n| n.is_finite() && *n >= 0.0);
        let (Some(first), Some(a), Some(b), Some(c)) = (
            device.first(),
            number(model),
            number(context),
            number(compute),
        ) else {
            continue;
        };
        let sum = if first.eq_ignore_ascii_case("host") {
            &mut host
        } else {
            &mut card
        };
        let (x, y, z) = sum.unwrap_or((0.0, 0.0, 0.0));
        *sum = Some((x + a, y + b, z + c));
    }
    card.or(host).context(
        "llama-fit-params printed no estimate. This build of llama.cpp may be too old for it",
    )
}

/// Totals, verdict and one plain sentence, by the rules in docs/API.md.
pub fn judge(
    models: Vec<FitModel>,
    card_mib: Option<f64>,
    other_used_mib: Option<f64>,
    margin_mib: f64,
) -> Fit {
    let total: f64 = models.iter().map(|m| m.total_mib).sum();
    let failed = models.iter().find_map(|m| Some((&m.id, m.error.as_ref()?)));
    let gib = |mib: f64| format!("{:.1} GB", mib / 1024.0);
    let mut error = None;
    let (verdict, text) = if let Some((id, why)) = failed {
        let text = format!("No estimate for {id}: {why}");
        error = Some(text.clone());
        ("unknown", text)
    } else if let Some(card) = card_mib.filter(|c| *c > 0.0) {
        let left = card - other_used_mib.unwrap_or(0.0) - total;
        let needs = format!("Needs about {} of the card's {}", gib(total), gib(card));
        let others = match other_used_mib.filter(|m| *m >= 1.0) {
            Some(m) => format!(", of which other programs use {}", gib(m)),
            None => String::new(),
        };
        if left < 0.0 {
            let text = format!(
                "{needs}{others}. That is {} too much, so it would run slowly.",
                gib(-left)
            );
            ("spills", text)
        } else if left < margin_mib {
            (
                "tight",
                format!("{needs}{others}. Only {} would be left.", gib(left)),
            )
        } else {
            (
                "fits",
                format!("{needs}{others}. {} would be left.", gib(left)),
            )
        }
    } else {
        let text = format!(
            "Needs about {}. The size of the card is not known.",
            gib(total)
        );
        ("unknown", text)
    };
    Fit {
        ok: error.is_none(),
        error,
        models,
        total_mib: total,
        card_mib,
        other_used_mib,
        margin_mib,
        verdict: verdict.into(),
        text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_are_added_up_and_the_pc_counts_only_alone() {
        let two = "noise\nCUDA0 511 72 65 \nCUDA1 100 8 5\nHost 9 9 9\n";
        assert_eq!(parse(two).unwrap(), (611.0, 80.0, 70.0));
        assert_eq!(parse("Host 511 72 65 \r\n").unwrap(), (511.0, 72.0, 65.0));
        assert!(parse("").is_err());
        assert!(parse("1 2 3\nx y z w\n").is_err());
    }

    #[test]
    fn verdicts_at_their_edges() {
        let model = |total_mib| FitModel {
            total_mib,
            ..FitModel::default()
        };
        let verdict = |total, card, other| judge(vec![model(total)], card, other, 1000.0).verdict;
        assert_eq!(verdict(8000.0, Some(10000.0), Some(1000.0)), "fits");
        assert_eq!(verdict(8001.0, Some(10000.0), Some(1000.0)), "tight");
        assert_eq!(verdict(9000.0, Some(10000.0), Some(1000.0)), "tight");
        assert_eq!(verdict(9001.0, Some(10000.0), Some(1000.0)), "spills");
        assert_eq!(verdict(9001.0, None, None), "unknown");
        let broken = FitModel {
            id: "x".into(),
            error: Some("why".into()),
            ..FitModel::default()
        };
        let fit = judge(vec![model(1.0), broken], Some(10000.0), None, 0.0);
        assert_eq!((fit.ok, fit.verdict.as_str()), (false, "unknown"));
        assert_eq!(fit.error.as_deref(), Some("No estimate for x: why"));
    }

    #[test]
    fn only_flags_about_memory_are_passed() {
        let flags = [
            ("ctk", "q8_0"),
            ("cache-type-v", "q8_0"),
            ("jinja", "true"),
            ("swa-full", "true"),
            ("nkvo", "false"),
        ];
        let m = ProfileModel {
            ctx: Some(4096),
            slots: Some(2),
            flags: flags.map(|(k, v)| (k.to_string(), v.to_string())).into(),
            ..ProfileModel::default()
        };
        let line = arguments(Path::new("m.gguf"), &m, 99).join(" ");
        let want =
            "-m m.gguf -ngl 99 -c 8192 -np 2 --cache-type-v q8_0 -ctk q8_0 --swa-full -fitp on";
        assert_eq!(line, want);
    }

    #[test]
    fn the_reason_is_found_among_a_backtrace() {
        let text = "0.00.011.370 I llama_fit_params: printing\n0.00.011.712 E gguf_init_from_file: failed to open GGUF file 'x' (No such file or directory)\nterminate called\n";
        assert!(why(text).starts_with("gguf_init_from_file: failed to open GGUF file"));
        assert_eq!(
            why("error: invalid argument: --x\n"),
            "invalid argument: --x"
        );
        assert_eq!(why(""), "it gave no reason");
    }
}
