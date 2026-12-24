//! models.ini, read and edited without disturbing comments, order or unknown keys. CRLF files stay CRLF.
use anyhow::{Context, Result, bail};
use dash_types::{ModelSettings, ProfileModel};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

const CTX_KEYS: [&str; 2] = ["c", "ctx-size"];
const SLOT_KEYS: [&str; 2] = ["parallel", "np"];
const DEFAULTS: &str = "*";

#[derive(Debug, Clone, Default)]
pub struct Ini {
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IniModel {
    pub id: String,
    pub path: String,
    pub mmproj: Option<String>,
    pub settings: ModelSettings,
}

/// Context per request and slots, from the server's total `--ctx-size` and `--parallel`. With a fixed number of slots
/// llama.cpp divides the context between them; with slots left to the server they share one pool.
pub fn split_ctx(ctx: Option<&str>, parallel: Option<&str>) -> ModelSettings {
    let number = |text: Option<&str>| text.and_then(|t| t.trim().parse::<u64>().ok());
    let Some(total) = number(ctx) else {
        return ModelSettings::default();
    };
    let slots = number(parallel)
        .and_then(|n| u32::try_from(n).ok())
        .filter(|n| *n >= 1);
    ModelSettings {
        ctx: Some(total / u64::from(slots.unwrap_or(1))),
        slots,
    }
}

/// Keys and values in the order they were first written. A later value replaces an earlier one in its place.
#[derive(Debug, Default)]
struct Items(Vec<(String, String)>);

impl Items {
    fn get(&self, keys: &[&str]) -> Option<&str> {
        let find = |key: &&str| self.0.iter().find(|(k, _)| k == key);
        keys.iter().find_map(find).map(|(_, v)| v.as_str())
    }

    fn set(&mut self, key: &str, value: String) {
        match self.0.iter_mut().find(|(k, _)| k == key) {
            Some((_, old)) => *old = value,
            None => self.0.push((key.to_string(), value)),
        }
    }

    fn remove(&mut self, keys: &[&str]) {
        self.0.retain(|(k, _)| !keys.contains(&k.as_str()));
    }
}

enum Line<'a> {
    Section(&'a str),
    Item(&'a str, &'a str),
    Other,
}

fn read_line(line: &str) -> Line<'_> {
    let line = line.trim_start_matches('\u{feff}').trim();
    if line.starts_with([';', '#']) {
        return Line::Other;
    }
    if let Some(rest) = line.strip_prefix('[') {
        return rest
            .split_once(']')
            .map_or(Line::Other, |(name, _)| Line::Section(name));
    }
    match line.split_once('=') {
        Some((key, value)) => Line::Item(key.trim(), value.trim()),
        None => Line::Other,
    }
}

impl Ini {
    pub fn read(path: &Path) -> Result<Self> {
        let shown = path.display();
        let bytes = std::fs::read(path)
            .with_context(|| format!("cannot read {shown}. Check that the file exists"))?;
        let text = String::from_utf8(bytes).ok().with_context(|| {
            format!("{shown} is not UTF-8 text. Open it in an editor and save it as UTF-8")
        })?;
        Ok(Ini { text })
    }

    /// Written to a temporary file, then renamed over the old one.
    pub fn write(&self, path: &Path) -> Result<()> {
        let mut name = path.as_os_str().to_owned();
        name.push(format!(".{}.tmp", std::process::id()));
        let temporary = PathBuf::from(name);
        let shown = path.display();
        let failed = || {
            format!(
                "cannot write {shown}. Check that the file is not read-only and not open elsewhere"
            )
        };
        std::fs::write(&temporary, &self.text).with_context(failed)?;
        let mut tries = 0;
        while let Err(e) = std::fs::rename(&temporary, path) {
            // On Windows a virus scanner or an editor can hold the file for a moment.
            tries += 1;
            if tries == 10 {
                let _ = std::fs::remove_file(&temporary);
                return Err(e).with_context(failed);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    }

    /// Sections in order. One that appears twice is put together.
    fn sections(&self) -> Vec<(String, Items)> {
        let mut out: Vec<(String, Items)> = Vec::new();
        let mut current = None;
        for line in self.text.lines() {
            match read_line(line) {
                Line::Section(name) => {
                    let known = out.iter().position(|(n, _)| n == name);
                    current = Some(known.unwrap_or_else(|| {
                        out.push((name.to_string(), Items::default()));
                        out.len() - 1
                    }));
                }
                Line::Item(key, value) => {
                    if let Some(i) = current {
                        out[i].1.set(key, value.to_string());
                    }
                }
                Line::Other => {}
            }
        }
        out
    }

    pub fn models(&self) -> Vec<IniModel> {
        let sections = self.sections();
        let common = sections.iter().find(|(name, _)| name == DEFAULTS);
        let common = common.map(|(_, items)| items);
        let models = sections.iter().filter(|(name, _)| name != DEFAULTS);
        models
            .filter_map(|(id, items)| {
                let get = |keys| items.get(keys).or_else(|| common?.get(keys));
                Some(IniModel {
                    id: id.clone(),
                    path: items.get(&["model", "m"])?.to_string(),
                    mmproj: items.get(&["mmproj", "mm"]).map(String::from),
                    settings: split_ctx(get(&CTX_KEYS), get(&SLOT_KEYS)),
                })
            })
            .collect()
    }

    pub fn defaults(&self) -> ModelSettings {
        let sections = self.sections();
        let found = sections.iter().find(|(name, _)| name == DEFAULTS);
        found.map_or_else(ModelSettings::default, |(_, items)| {
            split_ctx(items.get(&CTX_KEYS), items.get(&SLOT_KEYS))
        })
    }

    fn newline(&self) -> &'static str {
        if self.text.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        }
    }

    /// `model` may be `*`. `ctx` is per slot; `slots` None removes the setting. Same results as launcher.py's ini_write_settings.
    pub fn set(&mut self, model: &str, ctx: u64, slots: Option<u32>) -> Result<()> {
        let slots = slots.filter(|n| *n > 0);
        let Some(total) = ctx.checked_mul(u64::from(slots.unwrap_or(1))) else {
            bail!("a context of {ctx} tokens is too large");
        };
        let is_head = |line: &str| matches!(read_line(line), Line::Section(name) if name == model);
        if model == DEFAULTS && !self.text.lines().any(is_head) {
            self.add_defaults_section();
        }
        let newline = self.newline();
        let lines: Vec<&str> = self.text.split_inclusive('\n').collect();
        let Some(head) = lines.iter().position(|l| is_head(l)) else {
            bail!("[{model}] is not in models.ini");
        };
        let rest = &lines[head + 1..];
        let length = rest
            .iter()
            .position(|l| matches!(read_line(l), Line::Section(_)))
            .unwrap_or(rest.len());
        let (block, after) = rest.split_at(length);

        let is_setting = |line: &str| matches!(read_line(line), Line::Item(key, _) if CTX_KEYS.contains(&key) || SLOT_KEYS.contains(&key));
        let mut block: Vec<&str> = block.iter().copied().filter(|l| !is_setting(l)).collect();
        while block.last().is_some_and(|l| l.trim().is_empty()) {
            block.pop();
        }
        let mut text: String = lines[..=head].concat() + &block.concat();
        if !text.ends_with('\n') {
            text += newline;
        }
        text += &format!("c = {total}{newline}");
        if let Some(slots) = slots {
            text += &format!("parallel = {slots}{newline}");
        }
        if !after.is_empty() {
            text += newline;
        }
        text += &after.concat();
        if !text.ends_with('\n') {
            text += newline;
        }
        self.text = text;
        Ok(())
    }

    /// `[*]` goes under `version = 1`, or to the top of a file without that line.
    fn add_defaults_section(&mut self) {
        let newline = self.newline();
        let version = "version = 1";
        self.text = match self.text.split_once(version) {
            Some((before, after)) => {
                format!("{before}{version}{newline}{newline}[{DEFAULTS}]{after}")
            }
            None => format!(
                "[{DEFAULTS}]{newline}{}",
                self.text.trim_start_matches('\u{feff}')
            ),
        };
    }

    /// Adds a section for each new .gguf in `dir` (mmproj files are attached, not added). Returns the new ids. Same rules as launcher.py's scan_models and rescan.
    pub fn rescan(&mut self, dir: &Path) -> Result<Vec<String>> {
        let sections = self.sections();
        let ids: Vec<String> = sections.iter().map(|(id, _)| id.to_lowercase()).collect();
        let paths: Vec<String> = sections
            .iter()
            .filter_map(|(_, items)| items.get(&["model", "m"]).map(comparable))
            .collect();
        let newline = self.newline();
        let mut added = Vec::new();
        for found in scan(dir)? {
            let path = found.path.display().to_string();
            if paths.contains(&comparable(&path)) || ids.contains(&found.id.to_lowercase()) {
                continue;
            }
            self.text += newline;
            self.text += &found.section(newline);
            added.push(found.id);
        }
        Ok(added)
    }

    /// The first models.ini for a folder.
    pub fn create(dir: &Path, default_ctx: u64, gpu_layers: i64) -> Result<Self> {
        let mut text = format!(
            "version = 1\n\n; Defaults for every model. Keys are llama-server flags without the dashes.\n\
             [*]\nn-gpu-layers = {gpu_layers}\nc = {default_ctx}\n"
        );
        for found in scan(dir)? {
            text += "\n";
            text += &found.section("\n");
        }
        Ok(Ini { text })
    }

    /// Preset text for a profile: this file with the profile's settings applied. Same results as launcher.py's profile_preset. `flags` go to `[*]`.
    pub fn preset(
        &self,
        models: &[ProfileModel],
        flags: &BTreeMap<String, String>,
    ) -> Result<String> {
        let mut sections = self.sections();
        for wanted in models {
            if !sections.iter().any(|(id, _)| *id == wanted.id) {
                bail!("[{}] is not in models.ini", wanted.id);
            }
        }
        if !flags.is_empty() && !sections.iter().any(|(id, _)| id == DEFAULTS) {
            sections.insert(0, (DEFAULTS.to_string(), Items::default()));
        }
        let mut out = String::from("version = 1\n\n");
        for (id, items) in &mut sections {
            if id == DEFAULTS {
                apply_flags(items, flags);
            }
            if let Some(wanted) = models.iter().find(|m| m.id == *id) {
                apply(items, wanted)?;
            }
            out += &format!("[{id}]\n");
            for (key, value) in &items.0 {
                out += &format!("{key} = {value}\n");
            }
            out += "\n";
        }
        Ok(out)
    }
}

fn apply(items: &mut Items, wanted: &ProfileModel) -> Result<()> {
    let slots = wanted.slots.filter(|n| *n > 0);
    if let Some(ctx) = wanted.ctx.filter(|n| *n > 0) {
        let Some(total) = ctx.checked_mul(u64::from(slots.unwrap_or(1))) else {
            bail!("the context of {} is too large", wanted.id);
        };
        items.remove(&CTX_KEYS);
        items.set("c", total.to_string());
        if slots.is_none() {
            items.remove(&SLOT_KEYS);
        }
    }
    if let Some(slots) = slots {
        items.remove(&SLOT_KEYS);
        items.set("parallel", slots.to_string());
    }
    apply_flags(items, &wanted.flags);
    Ok(())
}

fn apply_flags(items: &mut Items, flags: &BTreeMap<String, String>) {
    for (key, value) in flags {
        // One line each: a line break in a value would add keys of its own.
        let value = value.replace(['\r', '\n'], " ");
        items.set(key.trim_start_matches('-'), value);
    }
}

struct Found {
    id: String,
    path: PathBuf,
    mmproj: Option<PathBuf>,
}

impl Found {
    fn section(&self, newline: &str) -> String {
        let mut out = format!(
            "[{}]{newline}model = {}{newline}",
            self.id,
            self.path.display()
        );
        if let Some(mmproj) = &self.mmproj {
            out += &format!("mmproj = {}{newline}", mmproj.display());
        }
        out
    }
}

/// Every usable .gguf, sorted without regard to case, with the picture part that belongs to it.
fn scan(dir: &Path) -> Result<Vec<Found>> {
    let shown = dir.display();
    let entries = std::fs::read_dir(dir).with_context(|| {
        format!("cannot read the models folder {shown}. Check models_dir in the settings")
    })?;
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.to_lowercase().ends_with(".gguf"))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let (pictures, models): (Vec<String>, Vec<String>) = names
        .into_iter()
        .partition(|n| n.to_lowercase().starts_with("mmproj"));
    let found = models.into_iter().map(|name| {
        let id = name[..name.len() - ".gguf".len()].to_string();
        let mut core = id.to_lowercase();
        for suffix in ["-q4_k_m", "-q5_k_m", "-q6_k", "-q8_0", "-f16"] {
            if let Some(shorter) = core.strip_suffix(suffix) {
                core = shorter.to_string();
            }
        }
        let mmproj = pictures.iter().find(|p| p.to_lowercase().contains(&core));
        Found {
            id,
            path: dir.join(&name),
            mmproj: mmproj.map(|p| dir.join(p)),
        }
    });
    Ok(found.collect())
}

/// The same file gives the same text: no `.` or `..`, and on Windows no difference by case or slash.
fn comparable(path: &str) -> String {
    let normal = if cfg!(windows) {
        path.replace('\\', "/").to_lowercase()
    } else {
        path.to_string()
    };
    let mut parts: Vec<&str> = Vec::new();
    for part in normal.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|p| *p != "..") => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    let start = if normal.starts_with('/') { "/" } else { "" };
    start.to_string() + &parts.join("/")
}
