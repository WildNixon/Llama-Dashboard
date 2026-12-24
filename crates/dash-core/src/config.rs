//! `config.json`, read the way launcher.py reads it: missing keys and a missing file get the old defaults.
use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

/// The group that watched ports belong to when config names no groups.
pub const DEFAULT_GROUP: &str = "watched";
pub const DEFAULT_ENGINE: &str = "default";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server_exe: String,
    pub models_dir: String,
    pub host: String,
    pub router_port: u16,
    pub dashboard_port: u16,
    pub models_max: u32,
    pub default_ctx: u64,
    pub default_gpu_layers: i64,
    pub extra_args: Vec<Value>,
    pub watch_ports: Vec<u16>,
    pub watch_names: BTreeMap<String, String>,
    // New in the Rust program; left out of the file we create.
    pub engines: BTreeMap<String, String>,
    pub fit_exe: Option<String>,
    pub watch_groups: BTreeMap<String, WatchGroup>,
    pub bandwidth_gbs: Option<f64>,
    pub fit_margin_mib: f64,
    pub log_max_mb: f64,
    pub keep_days: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WatchGroup {
    pub ports: Vec<u16>,
    pub names: BTreeMap<String, String>,
}

/// One watched port with the names config gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct WatchedPort {
    pub port: u16,
    pub name: String,
    pub group: String,
}

impl Default for Config {
    fn default() -> Self {
        let names = [
            ("8090", "phi"),
            ("8091", "magmell"),
            ("8092", "gemma"),
            ("8093", "qwen4b"),
            ("8094", "llama8b"),
        ];
        Self {
            server_exe: r"D:\Shiro\llm\llamacpp-cuda\llama-server.exe".into(),
            models_dir: r"D:\Shiro\llm\models".into(),
            host: "127.0.0.1".into(),
            router_port: 8080,
            dashboard_port: 8780,
            models_max: 2,
            default_ctx: 8192,
            default_gpu_layers: 99,
            extra_args: vec![],
            watch_ports: vec![8090, 8091, 8092, 8093, 8094],
            watch_names: names
                .iter()
                .map(|(a, b)| (a.to_string(), b.to_string()))
                .collect(),
            engines: BTreeMap::new(),
            fit_exe: None,
            watch_groups: BTreeMap::new(),
            bandwidth_gbs: None,
            fit_margin_mib: 600.0,
            log_max_mb: 50.0,
            keep_days: 90.0,
        }
    }
}

const NEW_KEYS: [&str; 7] = [
    "engines",
    "fit_exe",
    "watch_groups",
    "bandwidth_gbs",
    "fit_margin_mib",
    "log_max_mb",
    "keep_days",
];

impl Config {
    /// The config and what was wrong with it. A bad value falls back to its default and is named; the rest is kept.
    pub fn load(path: &Path) -> (Self, Vec<String>) {
        let defaults = Self::default();
        let mut merged = match serde_json::to_value(&defaults) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        };
        let text = match util::read_text(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                merged.retain(|k, _| !NEW_KEYS.contains(&k.as_str()));
                let text = serde_json::to_string_pretty(&merged).unwrap_or_default();
                let problems = match std::fs::write(path, text) {
                    Ok(()) => vec![],
                    Err(e) => vec![format!(
                        "config.json could not be created ({e}). Using the defaults."
                    )],
                };
                return (defaults, problems);
            }
            Err(e) => {
                return (
                    defaults,
                    vec![format!(
                        "config.json could not be read ({e}). Using the defaults."
                    )],
                );
            }
        };
        let asked: Map<String, Value> = match serde_json::from_str(&text) {
            Ok(m) => m,
            Err(e) => {
                return (
                    defaults,
                    vec![format!(
                        "config.json is not valid JSON ({e}). Using the defaults; correct the file and restart the dashboard."
                    )],
                );
            }
        };
        let mut problems = vec![];
        for (k, v) in asked {
            let old = merged.insert(k.clone(), v);
            if let Err(e) = serde_json::from_value::<Self>(Value::Object(merged.clone())) {
                problems.push(format!(
                    "config.json: {k} is not usable ({e}). Using its default."
                ));
                match old {
                    Some(o) => merged.insert(k, o),
                    None => merged.remove(&k),
                };
            }
        }
        (
            serde_json::from_value(Value::Object(merged)).unwrap_or(defaults),
            problems,
        )
    }

    pub fn router_url(&self) -> String {
        format!("http://{}:{}", self.host, self.router_port)
    }

    /// The program for an engine name; none means `default`.
    pub fn engine_exe(&self, name: Option<&str>) -> Result<(String, PathBuf), String> {
        let name = name.filter(|n| !n.is_empty()).unwrap_or(DEFAULT_ENGINE);
        if name == DEFAULT_ENGINE {
            return Ok((name.into(), PathBuf::from(&self.server_exe)));
        }
        match self.engines.get(name) {
            Some(p) => Ok((name.into(), PathBuf::from(p))),
            None => {
                let mut known = vec![DEFAULT_ENGINE.to_string()];
                known.extend(self.engines.keys().cloned());
                Err(format!(
                    "There is no engine named '{name}' in config.json. Add it under \"engines\", or use one of: {}.",
                    known.join(", ")
                ))
            }
        }
    }

    pub fn extra_args(&self) -> Vec<String> {
        self.extra_args
            .iter()
            .map(|v| {
                v.as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| v.to_string())
            })
            .collect()
    }

    /// Every watched port once, in config's order: `watch_ports` first, then ports only a group names.
    pub fn watched(&self) -> Vec<WatchedPort> {
        let mut ports = self.watch_ports.clone();
        ports.extend(
            self.watch_groups
                .values()
                .flat_map(|g| g.ports.iter().copied()),
        );
        let mut out: Vec<WatchedPort> = vec![];
        for port in ports {
            if out.iter().any(|w| w.port == port) {
                continue;
            }
            let group = self
                .watch_groups
                .iter()
                .find(|(_, g)| g.ports.contains(&port));
            let key = port.to_string();
            let name = group
                .and_then(|(_, g)| g.names.get(&key))
                .or_else(|| self.watch_names.get(&key));
            out.push(WatchedPort {
                port,
                name: name.cloned().unwrap_or_default(),
                group: group.map_or(DEFAULT_GROUP, |(n, _)| n).to_string(),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(text: &str) -> (Config, Vec<String>) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        std::fs::write(&p, text).unwrap();
        Config::load(&p)
    }

    #[test]
    fn missing_file_is_created_with_the_old_keys_only() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("config.json");
        let (c, problems) = Config::load(&p);
        assert!(problems.is_empty());
        assert_eq!(
            (c.router_port, c.dashboard_port, c.models_max),
            (8080, 8780, 2)
        );
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(
            v["watch_ports"],
            serde_json::json!([8090, 8091, 8092, 8093, 8094])
        );
        assert!(v.get("keep_days").is_none());
    }

    #[test]
    fn one_bad_value_does_not_lose_the_others() {
        let (c, problems) = load(r#"{"router_port": 9001, "models_max": "two", "unknown": 1}"#);
        assert_eq!((c.router_port, c.models_max), (9001, 2));
        assert_eq!(problems.len(), 1);
        assert!(problems[0].contains("models_max"));
    }

    #[test]
    fn a_byte_order_mark_and_broken_json() {
        assert_eq!(load("\u{feff}{\"router_port\": 9001}").0.router_port, 9001);
        let (c, problems) = load("{");
        assert_eq!(c.router_port, 8080);
        assert!(problems[0].contains("not valid JSON"));
    }

    #[test]
    fn watched_ports_know_their_group() {
        let (c, _) = load(
            r#"{"watch_ports": [1, 2], "watch_names": {"1": "one", "2": "old"},
                "watch_groups": {"g": {"ports": [2, 3], "names": {"2": "two"}}}}"#,
        );
        let w: Vec<_> = c
            .watched()
            .into_iter()
            .map(|w| (w.port, w.name, w.group))
            .collect();
        let want = [(1, "one", "watched"), (2, "two", "g"), (3, "", "g")];
        assert_eq!(w, want.map(|(p, n, g)| (p, n.to_string(), g.to_string())));
    }

    #[test]
    fn the_config_in_this_repository_loads() {
        let (c, problems) = load(include_str!("../../../config.json"));
        assert_eq!(problems, Vec::<String>::new());
        assert!(!c.watched().is_empty());
        assert!(
            c.watched()
                .iter()
                .all(|w| w.group == "shiro" && !w.name.is_empty())
        );
    }

    #[test]
    fn engines() {
        let (c, _) = load(r#"{"server_exe": "a", "engines": {"new": "b"}}"#);
        assert_eq!(c.engine_exe(None).unwrap().1, PathBuf::from("a"));
        assert_eq!(c.engine_exe(Some("new")).unwrap().1, PathBuf::from("b"));
        assert!(
            c.engine_exe(Some("x"))
                .unwrap_err()
                .contains("default, new")
        );
    }
}
