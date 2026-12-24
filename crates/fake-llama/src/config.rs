//! Behaviour that a test can change while the server runs. The file wins over the environment.
use serde_json::Value;
use std::sync::Mutex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Build {
    B9524,
    B13681,
}

impl Build {
    pub fn info(self) -> &'static str {
        match self {
            Build::B9524 => "b9524-59917d392",
            Build::B13681 => "b13681-1d113fe07",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub build: Build,
    pub load_ms: u64,
    pub prompt_tps: f64,
    pub gen_tps: f64,
    pub fail_load: Vec<String>,
    pub hang_load: Vec<String>,
    pub die_load: Vec<String>,
    pub no_output: Vec<String>,
    pub slow_start_ms: u64,
    /// How long a model's process runs before it opens its port.
    pub late_port_ms: u64,
    /// Whether /slots waits while a prompt is being read.
    pub slots_block: bool,
    /// Share of drafted tokens that is accepted. 0: no drafting.
    pub draft_accept: f64,
    pub crash_after_calls: u64,
    /// How long `llama-fit-params` takes.
    pub fit_ms: u64,
}

/// The last file that could be read, for the moment when a test is halfway through writing a new one.
static LAST_GOOD: Mutex<Value> = Mutex::new(Value::Null);

impl Config {
    pub fn read() -> Self {
        let file = match std::env::var("FAKE_LLAMA_CONFIG") {
            Err(_) => Value::Null,
            Ok(path) => {
                let read = std::fs::read(&path)
                    .ok()
                    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
                let mut last = LAST_GOOD.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(value) = read {
                    *last = value;
                }
                last.clone()
            }
        };
        Self::from(&file, |name| std::env::var(name).ok())
    }

    fn from(file: &Value, env: impl Fn(&str) -> Option<String>) -> Self {
        let text = |key: &str| -> Option<String> {
            match file.get(key) {
                Some(Value::String(s)) => Some(s.clone()),
                Some(Value::Null) | None => env(&format!("FAKE_LLAMA_{}", key.to_uppercase())),
                Some(other) => Some(other.to_string()),
            }
        };
        let list = |key: &str| -> Vec<String> {
            match file.get(key) {
                Some(Value::Array(items)) => items
                    .iter()
                    .filter_map(|v| v.as_str().map(String::from))
                    .collect(),
                _ => text(key)
                    .unwrap_or_default()
                    .split(',')
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(String::from)
                    .collect(),
            }
        };
        let number = |key: &str, default: f64| -> f64 {
            text(key)
                .and_then(|t| t.trim().parse::<f64>().ok())
                .filter(|n| n.is_finite() && *n >= 0.0)
                .unwrap_or(default)
        };
        let build = match text("build") {
            Some(b) if b.trim_start_matches('b') == "13681" => Build::B13681,
            _ => Build::B9524,
        };
        Config {
            build,
            load_ms: number("load_ms", 200.0) as u64,
            prompt_tps: number("prompt_tps", 5000.0).max(0.01),
            gen_tps: number("gen_tps", 200.0).max(0.01),
            fail_load: list("fail_load"),
            hang_load: list("hang_load"),
            die_load: list("die_load"),
            no_output: list("no_output"),
            slow_start_ms: number("slow_start_ms", 0.0) as u64,
            late_port_ms: number("late_port_ms", 0.0) as u64,
            slots_block: match text("slots_block").as_deref() {
                Some("true" | "1") => true,
                Some("false" | "0") => false,
                _ => build == Build::B9524,
            },
            draft_accept: number("draft_accept", 0.0).min(1.0),
            crash_after_calls: number("crash_after_calls", 0.0) as u64,
            fit_ms: number("fit_ms", 0.0) as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_file_wins_over_the_environment() {
        let env = |name: &str| match name {
            "FAKE_LLAMA_GEN_TPS" => Some("10".to_string()),
            "FAKE_LLAMA_FAIL_LOAD" => Some("a, b".to_string()),
            "FAKE_LLAMA_BUILD" => Some("b13681".to_string()),
            _ => None,
        };
        let c = Config::from(&json!({"gen_tps": 20, "no_output": ["x"]}), env);
        assert_eq!(c.gen_tps, 20.0);
        assert_eq!(c.fail_load, ["a", "b"]);
        assert_eq!(c.no_output, ["x"]);
        assert_eq!(c.build, Build::B13681);
        assert!(!c.slots_block);
        let c = Config::from(&json!({"build": "b9524"}), env);
        assert!(c.slots_block);
        assert_eq!(c.prompt_tps, 5000.0);
    }
}
