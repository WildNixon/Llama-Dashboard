//! Command line and preset file, with llama-server's short names turned into long ones.
use anyhow::{Context, Result, bail};
use std::collections::BTreeMap;

/// Long option name without dashes, to its value. `None` is a switch without a value.
pub type Options = BTreeMap<String, Option<String>>;

const ALIASES: &[(&str, &str)] = &[
    ("c", "ctx-size"),
    ("np", "parallel"),
    ("n-parallel", "parallel"),
    ("m", "model"),
    ("a", "alias"),
    ("ngl", "n-gpu-layers"),
    ("gpu-layers", "n-gpu-layers"),
    ("mm", "mmproj"),
    ("ctk", "cache-type-k"),
    ("ctv", "cache-type-v"),
    ("cram", "cache-ram"),
    ("fa", "flash-attn"),
    ("b", "batch-size"),
    ("ub", "ubatch-size"),
    ("t", "threads"),
    ("tb", "threads-batch"),
    ("md", "model-draft"),
    ("ngld", "n-gpu-layers-draft"),
    ("ts", "tensor-split"),
    ("ot", "override-tensor"),
    ("sm", "split-mode"),
    ("mg", "main-gpu"),
    ("kvu", "kv-unified"),
    ("lv", "log-verbosity"),
    ("fitp", "fit-print"),
    ("fitt", "fit-target"),
    ("fitc", "fit-ctx"),
];

const SWITCHES: &[&str] = &[
    "metrics",
    "no-metrics",
    "slots",
    "no-slots",
    "props",
    "mlock",
    "mmap",
    "no-mmap",
    "jinja",
    "no-jinja",
    "kv-unified",
    "no-kv-unified",
    "cont-batching",
    "no-cont-batching",
    "warmup",
    "no-warmup",
    "embeddings",
    "reranking",
    "offline",
    "ui",
    "no-ui",
    "webui",
    "no-webui",
    "models-autoload",
    "no-models-autoload",
    "context-shift",
    "no-context-shift",
    "swa-full",
    "version",
    "help",
    "cache-prompt",
    "no-cache-prompt",
    "kv-offload",
    "no-kv-offload",
    "cache-idle-slots",
    "no-cache-idle-slots",
];

/// Options of the router itself, which it does not hand to its children.
const ROUTER_ONLY: &[&str] = &[
    "models-preset",
    "models-max",
    "models-dir",
    "models-memory-margin",
    "models-autoload",
    "no-models-autoload",
    "host",
    "port",
    "model",
    "alias",
];

pub fn long_name(name: &str) -> String {
    let bare = name.trim_start_matches('-');
    ALIASES
        .iter()
        .find(|(short, _)| *short == bare)
        .map_or(bare, |(_, long)| long)
        .to_string()
}

pub fn parse(args: &[String]) -> Options {
    let mut out = Options::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if !arg.starts_with('-') {
            continue;
        }
        let name = long_name(arg);
        let takes_value = !SWITCHES.contains(&name.as_str());
        let value = args
            .get(i)
            .filter(|next| takes_value && !looks_like_option(next));
        if value.is_some() {
            i += 1;
        }
        out.insert(name, value.cloned());
    }
    out
}

/// `-1` is a value, `-c` is an option.
fn looks_like_option(arg: &str) -> bool {
    arg.strip_prefix('-')
        .is_some_and(|rest| !rest.starts_with(|c: char| c.is_ascii_digit()) && !rest.is_empty())
}

pub fn number(options: &Options, name: &str) -> Option<i64> {
    options.get(name)?.as_deref()?.trim().parse().ok()
}

pub fn text<'a>(options: &'a Options, name: &str) -> Option<&'a str> {
    options.get(name)?.as_deref()
}

/// The options for each model in a preset file. `default` is the section-less entry b9524 also lists.
pub fn read_preset(path: &str, router: &Options) -> Result<BTreeMap<String, Options>> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("cannot read the preset file {path}"))?;
    let mut sections: Vec<(String, Options)> = Vec::new();
    for (number, raw) in text.lines().enumerate() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let Some(name) = name.strip_suffix(']') else {
                bail!("{path} line {}: the section has no closing ]", number + 1);
            };
            sections.push((name.trim().to_string(), Options::new()));
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            bail!("{path} line {}: expected key = value", number + 1);
        };
        // `version = 1` stands above the first section.
        if let Some((_, options)) = sections.last_mut() {
            options.insert(long_name(key.trim()), Some(value.trim().to_string()));
        }
    }
    let from_router: Options = router
        .iter()
        .filter(|(name, _)| !ROUTER_ONLY.contains(&name.as_str()))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let mut common = Options::new();
    for (_, options) in sections.iter().filter(|(name, _)| name == "*") {
        common.extend(options.clone());
    }
    let mut out = BTreeMap::new();
    for (name, options) in sections.into_iter().filter(|(name, _)| name != "*") {
        let mut all = common.clone();
        all.extend(options);
        all.extend(from_router.clone());
        out.insert(name, all);
    }
    let mut default = common;
    default.extend(from_router);
    out.insert("default".to_string(), default);
    Ok(out)
}

/// Arguments for the child that serves `id`, in llama-server's order.
pub fn child_args(exe: &str, id: &str, port: u16, options: &Options) -> Vec<String> {
    let mut out: Vec<String> = [exe, "--host", "127.0.0.1"].map(String::from).into();
    let mut later = Vec::new();
    for (name, value) in options {
        let target = if matches!(name.as_str(), "metrics" | "log-colors") {
            &mut out
        } else {
            &mut later
        };
        push_option(target, name, value.as_deref());
    }
    out.extend([
        "--port".into(),
        port.to_string(),
        "--alias".into(),
        id.into(),
    ]);
    out.extend(later);
    out
}

fn push_option(out: &mut Vec<String>, name: &str, value: Option<&str>) {
    let on = |v: &str| matches!(v, "1" | "true" | "on" | "enabled" | "yes");
    match value {
        None => out.push(format!("--{name}")),
        Some(v) if SWITCHES.contains(&name) => {
            if on(v) {
                out.push(format!("--{name}"));
            } else {
                out.push(match name.strip_prefix("no-") {
                    Some(yes) => format!("--{yes}"),
                    None => format!("--no-{name}"),
                });
            }
        }
        Some(v) => out.extend([format!("--{name}"), v.to_string()]),
    }
}

/// The `preset` text llama-server shows in /models.
pub fn preset_text(id: &str, options: &Options) -> String {
    let mut out = format!("[{id}]\n");
    for (name, value) in options {
        out += &format!("{name} = {}\n", value.as_deref().unwrap_or("1"));
    }
    out + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn short_and_long_names_mean_the_same() {
        let a = parse(&words("-c 4096 -np 2 --metrics -ngl -1 -m x.gguf"));
        let b = parse(&words(
            "--metrics --ctx-size 4096 --parallel 2 --n-gpu-layers -1 --model x.gguf",
        ));
        assert_eq!(a, b);
        assert_eq!(number(&a, "n-gpu-layers"), Some(-1));
    }

    #[test]
    fn a_switch_in_a_preset_has_no_value_on_the_command_line() {
        let mut options = Options::new();
        options.insert("kv-unified".into(), Some("true".into()));
        options.insert("warmup".into(), Some("false".into()));
        options.insert("ctx-size".into(), Some("64".into()));
        assert_eq!(
            child_args("x", "id", 5, &options).join(" "),
            "x --host 127.0.0.1 --port 5 --alias id --ctx-size 64 --kv-unified --no-warmup"
        );
    }
}
