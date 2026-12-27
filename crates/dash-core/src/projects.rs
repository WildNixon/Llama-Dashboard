//! Projects and their profiles: `projects/*.toml`, plus the old `profiles.json` as project `default`.
use crate::{unknown_keys::unknown_keys, util};
use dash_types::{Profile, ProfileModel, Project};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use toml_edit::{DocumentMut, InlineTable, Item, Table, value};

/// The project that profiles.json's profiles belong to.
pub const DEFAULT_PROJECT: &str = "default";
/// In `blocked_by`: every watched port.
pub const ANY_WATCHED: &str = "*";
const DEFAULT_TIMEOUT_S: u64 = 300;
/// A little less, so that what is done once a second reads the files each time.
const SECOND: Duration = Duration::from_millis(900);

#[derive(Debug, Clone, Default)]
pub struct Loaded {
    pub project: Project,
    /// Per profile: extra groups that block it, and why it cannot be used.
    blocked_by: BTreeMap<String, Vec<String>>,
    errors: BTreeMap<String, String>,
    /// None for profiles.json.
    file: Option<PathBuf>,
}

/// A profile together with what its project says about it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Target {
    pub project: String,
    pub profile: Profile,
    pub engine: Option<String>,
    pub auto_restart: bool,
    pub allow_unattended: bool,
    pub blocked_by: Vec<String>,
    /// The TOML file it came from; none for profiles.json.
    pub(crate) file: Option<PathBuf>,
}

#[derive(Default)]
struct Cache {
    /// Name and text of every file, to notice a change whatever the clock says.
    seen: Vec<(PathBuf, String)>,
    read: Option<Instant>,
    loaded: Arc<Vec<Loaded>>,
}

pub struct Registry {
    dir: PathBuf,
    json: PathBuf,
    cache: Mutex<Cache>,
}

impl Registry {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            dir: data_dir.join("projects"),
            json: data_dir.join("profiles.json"),
            cache: Mutex::default(),
        }
    }

    /// Everything as the files said within the last second, or since we wrote one of them. For the page, which is sent
    /// out many times a second while calls run.
    pub fn recent(&self) -> Arc<Vec<Loaded>> {
        let mut cache = self.cache();
        if cache.read.is_none_or(|t| t.elapsed() >= SECOND) {
            self.read(&mut cache);
        }
        cache.loaded.clone()
    }

    fn cache(&self) -> MutexGuard<'_, Cache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Everything as the files say now. Reads them each time; they are few and small.
    pub fn load(&self) -> Arc<Vec<Loaded>> {
        let mut cache = self.cache();
        self.read(&mut cache);
        cache.loaded.clone()
    }

    fn read(&self, cache: &mut Cache) {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .map(|d| {
                d.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.extension().is_some_and(|x| x == "toml"))
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        if self.json.exists() {
            files.insert(0, self.json.clone());
        }
        let seen: Vec<(PathBuf, String)> = files
            .into_iter()
            .map(|p| {
                let text = util::read_text(&p).unwrap_or_else(|e| format!("\0{e}"));
                (p, text)
            })
            .collect();
        cache.read = Some(Instant::now());
        if cache.seen != seen {
            let loaded = seen
                .iter()
                .map(|(p, t)| {
                    if *p == self.json {
                        from_json(t)
                    } else {
                        from_toml(p, t)
                    }
                })
                .collect();
            cache.loaded = Arc::new(loaded);
            cache.seen = seen;
        }
    }

    /// The raw profiles.json for the old `GET /api/profiles`, and why it could not be read.
    pub fn old_profiles(&self) -> (Value, Option<String>) {
        let text = match util::read_text(&self.json) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return (serde_json::json!({}), None);
            }
            Err(e) => {
                return (
                    serde_json::json!({}),
                    Some(format!("profiles.json could not be read: {e}")),
                );
            }
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(v) if v.is_object() => (v, None),
            Ok(_) => (
                serde_json::json!({}),
                Some("profiles.json could not be read: top level must be an object".into()),
            ),
            Err(e) => (
                serde_json::json!({}),
                Some(format!("profiles.json could not be read: {e}")),
            ),
        }
    }

    pub fn exists(&self, project: &str) -> bool {
        self.load().iter().any(|l| l.project.id == project)
    }

    /// Finds `profile`, `project/profile`, or `profile` inside a named project.
    pub fn resolve(&self, name: &str, project: Option<&str>) -> Result<Target, String> {
        let all = self.load();
        if let Some(id) = project {
            let Some(l) = all.iter().find(|l| l.project.id == id) else {
                let known: Vec<&str> = all.iter().map(|l| l.project.id.as_str()).collect();
                return Err(format!(
                    "There is no project named '{id}'. Add projects/{id}.toml, or use one of: {}.",
                    list(&known)
                ));
            };
            return l.target(name.strip_prefix(&format!("{id}/")).unwrap_or(name));
        }
        if let Some((id, rest)) = name.split_once('/')
            && let Some(l) = all.iter().find(|l| l.project.id == id)
        {
            return l.target(rest);
        }
        let has = |l: &&Loaded| l.project.profiles.iter().any(|p| p.name == name);
        let mut found: Vec<&Loaded> = all
            .iter()
            .filter(|l| l.file.is_some())
            .filter(has)
            .collect();
        if found.is_empty() {
            found = all.iter().filter(has).collect();
        }
        match found.as_slice() {
            [one] => one.target(name),
            [] => {
                // A file that cannot be read may be the one that has it.
                let broken: Vec<&str> = all
                    .iter()
                    .filter_map(|l| l.project.error.as_deref())
                    .collect();
                let names: Vec<&str> = all
                    .iter()
                    .flat_map(|l| l.project.profiles.iter().map(|p| p.name.as_str()))
                    .collect();
                Err(format!(
                    "There is no profile named '{name}' in profiles.json or the projects folder. Known: {}.{}{}",
                    list(&names),
                    if broken.is_empty() { "" } else { " " },
                    broken.join(" ")
                ))
            }
            many => {
                let choices: Vec<String> = many
                    .iter()
                    .map(|l| format!("{}/{name}", l.project.id))
                    .collect();
                let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
                Err(format!(
                    "Several projects have a profile named '{name}'. Use one of: {}.",
                    list(&choices)
                ))
            }
        }
    }

    /// Writes a model's new context and slots into the profile's own file. False when the profile does not name it.
    pub fn save_settings(
        &self,
        t: &Target,
        model: &str,
        ctx: u64,
        slots: Option<u32>,
    ) -> Result<bool, String> {
        if !t.profile.models.iter().any(|m| m.id == model) {
            return Ok(false);
        }
        let path = t.file.as_ref().unwrap_or(&self.json);
        let shown = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let text = util::read_text(path).map_err(|e| format!("{shown} could not be read: {e}"))?;
        let new = match t.file {
            Some(_) => edit_toml(&text, &t.profile.name, model, ctx, slots),
            None => edit_json(&text, &t.profile.name, model, ctx, slots),
        }
        .map_err(|e| format!("{shown}: {e}"))?;
        util::write_whole(path, &new).map_err(|e| format!("{shown} could not be written: {e}"))?;
        self.cache().read = None;
        Ok(true)
    }

    /// The project and name that `key` means: `project/name`, or a bare name. A profile that cannot be used is found
    /// too, so that it can still be renamed or deleted.
    pub fn locate(&self, key: &str) -> Result<(String, String), String> {
        let all = self.load();
        let has = |l: &Loaded, n: &str| l.project.profiles.iter().any(|p| p.name == n);
        if let Some((id, name)) = key.split_once('/')
            && all.iter().any(|l| l.project.id == id && has(l, name))
        {
            return Ok((id.into(), name.into()));
        }
        let mut found: Vec<&Loaded> = all
            .iter()
            .filter(|l| l.file.is_some() && has(l, key))
            .collect();
        if found.is_empty() {
            found = all.iter().filter(|l| has(l, key)).collect();
        }
        match found.as_slice() {
            [one] => Ok((one.project.id.clone(), key.into())),
            [] => Err(format!(
                "There is no profile named '{key}' in profiles.json or the projects folder."
            )),
            _ => Err(format!(
                "Several projects have a profile named '{key}'. Write the project in front."
            )),
        }
    }

    /// A new profile in profiles.json, which is made if it is not there.
    pub fn add(
        &self,
        name: &str,
        models: &[ProfileModel],
        description: &str,
    ) -> Result<(), String> {
        self.change(DEFAULT_PROJECT, |text, is_new| {
            add_json(text, is_new, name, models, description)
        })
    }

    /// A copy of profile `from`, in the same file.
    pub fn copy(
        &self,
        project: &str,
        from: &str,
        name: &str,
        description: &str,
    ) -> Result<(), String> {
        self.change(project, |text, _| {
            if project == DEFAULT_PROJECT {
                copy_json(text, from, name, description)
            } else {
                copy_toml(text, from, name, description)
            }
        })
    }

    pub fn rename(&self, project: &str, from: &str, to: &str) -> Result<(), String> {
        self.change(project, |text, _| {
            if project == DEFAULT_PROJECT {
                rename_json(text, from, to)
            } else {
                rename_toml(text, from, to)
            }
        })
    }

    pub fn delete(&self, project: &str, name: &str) -> Result<(), String> {
        self.change(project, |text, _| {
            if project == DEFAULT_PROJECT {
                delete_json(text, name)
            } else {
                delete_toml(text, name)
            }
        })
    }

    /// Why `name` cannot be the name of a profile in `project`. `but` is the profile being renamed.
    pub fn name_error(&self, project: &str, name: &str, but: Option<&str>) -> Option<String> {
        let fine = |c: char| c.is_alphanumeric() || " -_.".contains(c);
        if name.is_empty() || name.chars().count() > 40 || !name.chars().all(fine) {
            return Some(
                "Use 1 to 40 letters, numbers, spaces, hyphens, underscores or dots.".into(),
            );
        }
        let taken = self.load().iter().any(|l| {
            l.project.id == project
                && l.project.profiles.iter().any(|p| {
                    Some(p.name.as_str()) != but && p.name.to_lowercase() == name.to_lowercase()
                })
        });
        taken.then(|| format!("There is already a profile named '{name}'."))
    }

    /// Reads the project's file, changes its text and writes it. A file that cannot be read is left alone.
    fn change(
        &self,
        project: &str,
        how: impl FnOnce(&str, bool) -> Result<String, String>,
    ) -> Result<(), String> {
        let path = if project == DEFAULT_PROJECT {
            self.json.clone()
        } else {
            let all = self.load();
            all.iter()
                .find(|l| l.project.id == project)
                .and_then(|l| l.file.clone())
                .ok_or_else(|| format!("There is no project named '{project}'."))?
        };
        let shown = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let (text, is_new) = match util::read_text(&path) {
            Ok(t) => (t, false),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && path == self.json => {
                ("{}".into(), true)
            }
            Err(e) => return Err(format!("{shown} could not be read: {e}")),
        };
        let new = how(&text, is_new).map_err(|e| format!("{shown}: {e}"))?;
        util::write_whole(&path, &new).map_err(|e| format!("{shown} could not be written: {e}"))?;
        self.cache().read = None;
        Ok(())
    }

    /// Copies every profile of profiles.json into `projects/imported.toml`. Returns the file and the number of profiles.
    pub fn import(&self) -> Result<(PathBuf, usize), String> {
        let out = self.dir.join("imported.toml");
        let text = util::read_text(&self.json)
            .map_err(|e| format!("profiles.json could not be read: {e}"))?;
        let loaded = from_json(&text);
        if let Some(e) = loaded.project.error {
            return Err(e);
        }
        if let Some((name, e)) = loaded.errors.first_key_value() {
            return Err(format!(
                "Profile '{name}' in profiles.json: {e}. Correct it, then import again."
            ));
        }
        let toml = to_toml(&loaded);
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("The projects folder could not be made: {e}"))?;
        use std::io::Write;
        let made = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&out);
        let made = made.and_then(|mut f| f.write_all(toml.as_bytes()));
        self.cache().read = None;
        match made {
            Ok(()) => Ok((out, loaded.project.profiles.len())),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(
                "projects/imported.toml already exists and was left alone. Rename or delete it to import again.".into(),
            ),
            Err(e) => Err(format!("projects/imported.toml could not be written: {e}")),
        }
    }
}

impl Loaded {
    fn target(&self, name: &str) -> Result<Target, String> {
        let p = &self.project;
        if let Some(e) = self.errors.get(name) {
            return Err(format!("Profile '{name}': {e}"));
        }
        let Some(profile) = p.profiles.iter().find(|x| x.name == name) else {
            let names: Vec<&str> = p.profiles.iter().map(|x| x.name.as_str()).collect();
            return Err(match &p.error {
                Some(e) => format!(
                    "There is no profile named '{name}' in project {}: {e}",
                    p.id
                ),
                None => format!(
                    "There is no profile named '{name}' in project {}. It has: {}.",
                    p.id,
                    list(&names)
                ),
            });
        };
        let mut blocked_by = p.blocked_by.clone();
        blocked_by.extend(self.blocked_by.get(name).cloned().unwrap_or_default());
        Ok(Target {
            project: p.id.clone(),
            profile: profile.clone(),
            engine: p.engine.clone(),
            auto_restart: p.auto_restart,
            allow_unattended: p.allow_unattended,
            blocked_by,
            file: self.file.clone(),
        })
    }
}

fn list(names: &[&str]) -> String {
    if names.is_empty() {
        "none".into()
    } else {
        names.join(", ")
    }
}

fn flag_text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Bool(_) | Value::Number(_) => Some(v.to_string()),
        _ => None,
    }
}

fn flags(v: Option<&Value>, whose: &str) -> Result<BTreeMap<String, String>, String> {
    let Some(v) = v.filter(|v| !v.is_null()) else {
        return Ok(BTreeMap::new());
    };
    let Some(m) = v.as_object() else {
        return Err(format!(
            "flags for {whose} must be a table of names and values"
        ));
    };
    m.iter()
        .map(|(k, v)| {
            let text = flag_text(v).ok_or_else(|| {
                format!("flag {k} for {whose} must be a number, a text or true/false")
            })?;
            Ok((k.clone(), text))
        })
        .collect()
}

fn whole(v: Option<&Value>, what: &str) -> Result<Option<u64>, String> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v) => match v.as_u64() {
            Some(n) if n > 0 => Ok(Some(n)),
            _ => Err(format!("{what} must be a positive whole number")),
        },
    }
}

/// Both file kinds have the same shape once read, so one reader serves both.
fn read_model(v: &Value) -> Result<ProfileModel, String> {
    let id = v
        .get("id")
        .and_then(Value::as_str)
        .ok_or("each profile model needs an \"id\"")?;
    let slots = whole(v.get("slots"), &format!("slots for {id}"))?;
    Ok(ProfileModel {
        id: id.into(),
        role: v
            .get("role")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        ctx: whole(v.get("ctx"), &format!("ctx for {id}"))?,
        slots: slots
            .map(|n| u32::try_from(n).map_err(|_| format!("slots for {id} is too large")))
            .transpose()?,
        flags: flags(v.get("flags"), id)?,
        min_tps: v
            .get("min_tps")
            .and_then(Value::as_f64)
            .filter(|t| *t > 0.0),
    })
}

fn add_profile(l: &mut Loaded, name: &str, v: &Value) {
    let mut problem = None;
    let mut profile = Profile {
        name: name.into(),
        description: v
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        load_timeout_s: v
            .get("load_timeout_s")
            .and_then(Value::as_f64)
            .filter(|t| *t >= 1.0)
            .map_or(DEFAULT_TIMEOUT_S, |t| t as u64),
        ..Profile::default()
    };
    match whole(v.get("models_max"), "models_max") {
        Ok(n) => profile.models_max = n.map(|n| n.min(1000) as u32),
        Err(e) => problem = Some(e),
    }
    match flags(v.get("flags"), "the profile") {
        Ok(f) => profile.flags = f,
        Err(e) => problem = Some(e),
    }
    for m in v
        .get("models")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        match read_model(m) {
            Ok(m) if profile.models.iter().any(|x| x.id == m.id) => {
                problem = Some(format!("model {} is listed twice", m.id));
            }
            Ok(m) => profile.models.push(m),
            Err(e) => problem = Some(e),
        }
    }
    if profile.models.is_empty() && problem.is_none() {
        problem = Some("the profile lists no models".into());
    }
    let mut blocked = strings(v.get("blocked_by"));
    if v.get("refuse_if_shiro_running")
        .is_some_and(|x| x.as_bool() == Some(true))
    {
        blocked.push(ANY_WATCHED.into());
    }
    if !blocked.is_empty() {
        l.blocked_by.insert(name.into(), blocked);
    }
    if let Some(e) = problem {
        l.errors.insert(name.into(), e);
    }
    l.project.profiles.push(profile);
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

fn from_json(text: &str) -> Loaded {
    let mut l = Loaded {
        project: Project {
            id: DEFAULT_PROJECT.into(),
            name: "profiles.json".into(),
            ..Project::default()
        },
        ..Loaded::default()
    };
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => m
            .iter()
            .filter(|(_, v)| v.is_object())
            .for_each(|(k, v)| add_profile(&mut l, k, v)),
        Ok(_) => {
            l.project.error =
                Some("profiles.json could not be read: top level must be an object".into())
        }
        Err(e) => l.project.error = Some(format!("profiles.json could not be read: {e}")),
    }
    l
}

fn from_toml(path: &Path, text: &str) -> Loaded {
    let id = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let shown = format!("projects/{id}.toml");
    let mut l = Loaded {
        project: Project {
            id: id.clone(),
            name: id.clone(),
            ..Project::default()
        },
        file: Some(path.into()),
        ..Loaded::default()
    };
    let table = match toml::from_str::<toml::Table>(text) {
        Ok(t) => t,
        Err(e) => {
            let why = if let Some(io) = text.strip_prefix('\0') {
                io.to_string()
            } else {
                e.to_string()
            };
            l.project.error = Some(format!("{shown} could not be read: {}", why.trim()));
            return l;
        }
    };
    if id.is_empty()
        || !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        l.project.error = Some(format!(
            "{shown}: the file name may only have a-z, 0-9 and '-'. Rename it."
        ));
        return l;
    }
    if id == DEFAULT_PROJECT {
        l.project.error = Some(format!(
            "{shown}: the name 'default' belongs to profiles.json. Rename the file to use it."
        ));
        return l;
    }
    l.project.warnings = unknown_keys(text);
    let v = serde_json::to_value(&table).unwrap_or_default();
    let mut problems = vec![];
    let mut flag = |key: &str| match v.get(key) {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            problems.push(format!("{shown}: {key} must be true or false."));
            false
        }
    };
    l.project.auto_restart = flag("auto_restart");
    l.project.allow_unattended = flag("allow_unattended");
    if let Some(n) = v.get("name").and_then(Value::as_str) {
        l.project.name = n.into();
    }
    l.project.engine = v.get("engine").and_then(Value::as_str).map(str::to_string);
    l.project.blocked_by = strings(v.get("blocked_by"));
    for (name, p) in v
        .get("profile")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
    {
        add_profile(&mut l, name, p);
    }
    problems.extend(
        l.errors
            .iter()
            .map(|(n, e)| format!("{shown}: profile {n}: {e}.")),
    );
    if !problems.is_empty() {
        l.project.error = Some(problems.join(" "));
    }
    l
}

fn edit_json(
    text: &str,
    profile: &str,
    model: &str,
    ctx: u64,
    slots: Option<u32>,
) -> Result<String, String> {
    let mut all: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let models = all
        .get_mut(profile)
        .and_then(|p| p.get_mut("models"))
        .and_then(Value::as_array_mut);
    for m in models.into_iter().flatten() {
        if m.get("id").and_then(Value::as_str) != Some(model) {
            continue;
        }
        let Some(m) = m.as_object_mut() else { continue };
        m.insert("ctx".into(), ctx.into());
        match slots {
            Some(n) => _ = m.insert("slots".into(), n.into()),
            None => _ = m.shift_remove("slots"),
        }
    }
    serde_json::to_string_pretty(&all).map_err(|e| e.to_string())
}

type Object = serde_json::Map<String, Value>;

fn object(text: &str) -> Result<Object, String> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(m)) => Ok(m),
        Ok(_) => Err("top level must be an object".into()),
        Err(e) => Err(e.to_string()),
    }
}

fn pretty(all: Object) -> Result<String, String> {
    serde_json::to_string_pretty(&all).map_err(|e| e.to_string())
}

const GONE: &str = "the profile has gone from the file";

fn add_json(
    text: &str,
    is_new: bool,
    name: &str,
    models: &[ProfileModel],
    description: &str,
) -> Result<String, String> {
    let mut all = if is_new { Object::new() } else { object(text)? };
    let models: Vec<Value> = models
        .iter()
        .map(|m| {
            let mut row = Object::new();
            row.insert("id".into(), m.id.as_str().into());
            if let Some(n) = m.ctx {
                row.insert("ctx".into(), n.into());
            }
            if let Some(n) = m.slots {
                row.insert("slots".into(), n.into());
            }
            row.into()
        })
        .collect();
    let profile = serde_json::json!({"description": description, "models": models, "load_timeout_s": DEFAULT_TIMEOUT_S});
    all.insert(name.into(), profile);
    pretty(all)
}

fn copy_json(text: &str, from: &str, name: &str, description: &str) -> Result<String, String> {
    let mut all = object(text)?;
    let mut new = all
        .get(from)
        .and_then(Value::as_object)
        .ok_or(GONE)?
        .clone();
    new.insert("description".into(), description.into());
    all.insert(name.into(), new.into());
    pretty(all)
}

fn rename_json(text: &str, from: &str, to: &str) -> Result<String, String> {
    let all = object(text)?;
    if !all.contains_key(from) {
        return Err(GONE.into());
    }
    // Built again, so that it keeps its place.
    pretty(
        all.into_iter()
            .map(|(k, v)| (if k == from { to.into() } else { k }, v))
            .collect(),
    )
}

fn delete_json(text: &str, name: &str) -> Result<String, String> {
    let mut all = object(text)?;
    all.shift_remove(name).ok_or(GONE)?;
    pretty(all)
}

/// The `profile` table of a project file.
fn profiles_of(doc: &mut DocumentMut) -> Result<&mut dyn toml_edit::TableLike, String> {
    doc.get_mut("profile")
        .and_then(Item::as_table_like_mut)
        .ok_or_else(|| GONE.into())
}

fn parse_toml(text: &str) -> Result<DocumentMut, String> {
    text.parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())
}

/// Moves a copied table, and the tables inside it, behind everything else in the file.
fn to_the_end_of_file(item: &mut Item) {
    match item {
        Item::Table(t) => {
            t.set_position(Some(isize::MAX));
            t.iter_mut().for_each(|(_, v)| to_the_end_of_file(v));
        }
        Item::ArrayOfTables(a) => a.iter_mut().for_each(|t| {
            t.set_position(Some(isize::MAX));
            t.iter_mut().for_each(|(_, v)| to_the_end_of_file(v));
        }),
        _ => {}
    }
}

fn copy_toml(text: &str, from: &str, name: &str, description: &str) -> Result<String, String> {
    let mut doc = parse_toml(text)?;
    let profiles = profiles_of(&mut doc)?;
    let mut new = profiles.get(from).ok_or(GONE)?.clone();
    to_the_end_of_file(&mut new);
    if let Item::Table(t) = &mut new {
        t.decor_mut().set_prefix("\n");
    }
    if let Some(t) = new.as_table_like_mut() {
        match t.get_mut("description").and_then(Item::as_value_mut) {
            Some(old) => {
                let mut v = toml_edit::Value::from(description);
                *v.decor_mut() = old.decor().clone();
                *old = v;
            }
            None => _ = t.insert("description", value(description)),
        }
    }
    profiles.insert(name, new);
    Ok(doc.to_string())
}

fn rename_toml(text: &str, from: &str, to: &str) -> Result<String, String> {
    let mut doc = parse_toml(text)?;
    let profiles = profiles_of(&mut doc)?;
    let it = profiles.remove(from).ok_or(GONE)?;
    profiles.insert(to, it);
    Ok(doc.to_string())
}

fn delete_toml(text: &str, name: &str) -> Result<String, String> {
    let mut doc = parse_toml(text)?;
    profiles_of(&mut doc)?.remove(name).ok_or(GONE)?;
    Ok(doc.to_string())
}

fn edit_toml(
    text: &str,
    profile: &str,
    model: &str,
    ctx: u64,
    slots: Option<u32>,
) -> Result<String, String> {
    let mut doc: DocumentMut = text
        .parse()
        .map_err(|e: toml_edit::TomlError| e.to_string())?;
    let models = doc
        .get_mut("profile")
        .and_then(|p| p.get_mut(profile))
        .and_then(|p| p.get_mut("models"))
        .ok_or("the profile has gone from the file")?;
    let ctx = i64::try_from(ctx).map_err(|e| e.to_string())?;
    let set = |t: &mut dyn toml_edit::TableLike| {
        put(t, "ctx", ctx);
        match slots {
            Some(n) => put(t, "slots", i64::from(n)),
            None => _ = t.remove("slots"),
        }
    };
    let is_it = |t: &dyn toml_edit::TableLike| t.get("id").and_then(Item::as_str) == Some(model);
    if let Some(a) = models.as_array_mut() {
        a.iter_mut()
            .filter_map(|v| v.as_inline_table_mut())
            .filter(|t| is_it(*t))
            .for_each(|t| set(t));
    } else if let Some(a) = models.as_array_of_tables_mut() {
        a.iter_mut().filter(|t| is_it(*t)).for_each(|t| set(t));
    }
    Ok(doc.to_string())
}

fn put(t: &mut dyn toml_edit::TableLike, key: &str, n: i64) {
    let mut new = toml_edit::Value::from(n);
    // Only the value is replaced: line breaks and comments before it belong to the key.
    if let Some(old) = t.get_mut(key).and_then(Item::as_value_mut) {
        *new.decor_mut() = old.decor().clone();
        *old = new;
    } else {
        t.insert(key, Item::Value(new));
    }
}

fn to_toml(l: &Loaded) -> String {
    let mut doc = DocumentMut::new();
    doc.decor_mut()
        .set_prefix("# Made from profiles.json, which is unchanged. Edit this file from now on.\n");
    doc["name"] = value("Imported profiles");
    doc["auto_restart"] = value(false);
    doc["allow_unattended"] = value(false);
    let mut profiles = Table::new();
    profiles.set_implicit(true);
    let table = |m: &BTreeMap<String, String>| {
        m.iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect::<InlineTable>()
    };
    for p in &l.project.profiles {
        let mut t = Table::new();
        t["description"] = value(&p.description);
        t["load_timeout_s"] = value(p.load_timeout_s as i64);
        if let Some(n) = p.models_max {
            t["models_max"] = value(i64::from(n));
        }
        if let Some(b) = l.blocked_by.get(&p.name) {
            t["blocked_by"] = value(b.iter().collect::<toml_edit::Array>());
        }
        if !p.flags.is_empty() {
            t["flags"] = value(table(&p.flags));
        }
        let mut models = toml_edit::Array::new();
        for m in &p.models {
            let mut row = InlineTable::new();
            row.insert("role", m.role.as_str().into());
            row.insert("id", m.id.as_str().into());
            if let Some(n) = m.ctx {
                row.insert("ctx", (n as i64).into());
            }
            if let Some(n) = m.slots {
                row.insert("slots", i64::from(n).into());
            }
            if !m.flags.is_empty() {
                row.insert("flags", table(&m.flags).into());
            }
            let mut row = toml_edit::Value::from(row);
            row.decor_mut().set_prefix("\n  ");
            models.push_formatted(row);
        }
        models.set_trailing("\n");
        models.set_trailing_comma(true);
        t["models"] = value(models);
        profiles.insert(&p.name, Item::Table(t));
    }
    doc["profile"] = Item::Table(profiles);
    doc.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OLD: &str = r#"{
  "both": {"description": "old", "models": [{"id": "A", "role": "w", "ctx": 4096, "slots": 1}], "refuse_if_shiro_running": true},
  "only-old": {"models": [{"id": "A", "flags": {"mlock": true, "ub": 256}}, {"id": "B"}], "models_max": 3, "load_timeout_s": 60},
  "bad": {"models": [{"id": "A", "ctx": 0}]}
}"#;
    const NEW: &str = r#"# mine
name = "One"
blocked_by = ["g"]

[profile.both]
flags = { cache-ram = 2048 } # keep
models = [
  { role = "w", id = "A", ctx = 100, slots = 1, min_tps = 20 }, # first
  { id = "B", ctx = 200 },
]

[[profile.long.models]]
id = "A" # the id
ctx = 7 # small
"#;

    fn registry(files: &[(&str, &str)]) -> (tempfile::TempDir, Registry) {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("projects")).unwrap();
        files
            .iter()
            .for_each(|(n, t)| std::fs::write(d.path().join(n), t).unwrap());
        let r = Registry::new(d.path());
        (d, r)
    }

    #[test]
    fn what_can_be_read_can_be_saved_and_checked() {
        // TOML 1.1: a table in braces over several lines, with a comma at its end.
        let text = r#"name = "P"
colour = 1
[profile.p]
models = [
  {
    id = "A",
    ctx = 4096, # the writer
    slots = 1,
  },
]
"#;
        toml::from_str::<toml::Table>(text).unwrap();
        let new = edit_toml(text, "p", "A", 8192, Some(2)).unwrap();
        let want = text
            .replace("4096", "8192")
            .replace("slots = 1", "slots = 2");
        assert_eq!(new, want);
        assert_eq!(crate::unknown_keys::unknown_keys(text).len(), 1);
    }

    #[test]
    fn names_are_found_the_way_the_contract_says() {
        let (d, r) = registry(&[("profiles.json", OLD), ("projects/one.toml", NEW)]);
        assert_eq!(r.resolve("both", None).unwrap().project, "one");
        assert_eq!(r.resolve("default/both", None).unwrap().project, "default");
        assert_eq!(r.resolve("only-old", None).unwrap().project, "default");
        assert_eq!(
            r.resolve("one/both", None).unwrap().profile.models[0].min_tps,
            Some(20.0)
        );
        assert!(r.resolve("none", None).unwrap_err().contains("no profile"));
        assert!(
            r.resolve("both", Some("zz"))
                .unwrap_err()
                .contains("no project")
        );
        assert!(
            r.resolve("bad", None)
                .unwrap_err()
                .contains("positive whole number")
        );
        // A second project with the same profile name makes the bare name unclear, without a restart.
        std::fs::write(d.path().join("projects/two.toml"), NEW).unwrap();
        let e = r.resolve("both", None).unwrap_err();
        assert!(e.contains("one/both, two/both"), "{e}");
    }

    #[test]
    fn what_blocks_a_profile() {
        let (_d, r) = registry(&[("profiles.json", OLD), ("projects/one.toml", NEW)]);
        assert_eq!(r.resolve("one/both", None).unwrap().blocked_by, ["g"]);
        assert_eq!(
            r.resolve("default/both", None).unwrap().blocked_by,
            [ANY_WATCHED]
        );
        assert!(r.resolve("only-old", None).unwrap().blocked_by.is_empty());
    }

    #[test]
    fn a_broken_file_disturbs_nothing_else() {
        let (d, r) = registry(&[
            ("projects/one.toml", NEW),
            ("projects/bad.toml", "name = "),
            ("projects/A B.toml", NEW),
        ]);
        let all = r.load();
        let error = |id: &str| {
            all.iter()
                .find(|l| l.project.id == id)
                .unwrap()
                .project
                .error
                .clone()
        };
        assert!(error("bad").unwrap().contains("could not be read"));
        assert!(error("A B").unwrap().contains("Rename"));
        assert_eq!(error("one"), None);
        assert!(all.iter().all(|l| l.project.warnings.is_empty()));
        // One that only has a key too many works, and says so.
        let more = NEW.replace("ctx = 100", "ctx = 100, contxt = 7");
        std::fs::write(d.path().join("projects/one.toml"), more).unwrap();
        let p = &r
            .load()
            .iter()
            .find(|l| l.project.id == "one")
            .unwrap()
            .project
            .clone();
        assert_eq!((p.warnings.len(), &p.error), (1, &None));
        assert!(
            p.warnings[0].starts_with("Line 8: \"contxt\""),
            "{:?}",
            p.warnings
        );
        assert!(r.resolve("both", None).is_ok());
    }

    #[test]
    fn editing_keeps_comments_and_order() {
        let (d, r) = registry(&[("projects/one.toml", NEW)]);
        let t = r.resolve("both", None).unwrap();
        assert!(r.save_settings(&t, "A", 8192, None).unwrap());
        assert!(!r.save_settings(&t, "Z", 8192, None).unwrap());
        let text = std::fs::read_to_string(d.path().join("projects/one.toml")).unwrap();
        assert!(
            text.contains("id = \"A\", ctx = 8192, min_tps = 20 }, # first"),
            "{text}"
        );
        assert!(text.contains("# keep") && text.starts_with("# mine"));
        let t = r.resolve("long", None).unwrap();
        r.save_settings(&t, "A", 9, Some(2)).unwrap();
        let text = std::fs::read_to_string(d.path().join("projects/one.toml")).unwrap();
        assert!(text.contains("ctx = 9 # small\nslots = 2"), "{text}");
    }

    #[test]
    fn editing_profiles_json() {
        let (d, r) = registry(&[("profiles.json", OLD)]);
        let t = r.resolve("both", None).unwrap();
        r.save_settings(&t, "A", 512, None).unwrap();
        let v: Value =
            serde_json::from_str(&std::fs::read_to_string(d.path().join("profiles.json")).unwrap())
                .unwrap();
        assert_eq!(
            v["both"]["models"][0],
            serde_json::json!({"id": "A", "role": "w", "ctx": 512})
        );
        assert_eq!(
            v.as_object().unwrap().keys().collect::<Vec<_>>(),
            ["both", "only-old", "bad"]
        );
    }

    #[test]
    fn adding_renaming_and_deleting_keep_the_rest_of_the_file() {
        let (d, r) = registry(&[("profiles.json", OLD), ("projects/one.toml", NEW)]);
        let toml = || std::fs::read_to_string(d.path().join("projects/one.toml")).unwrap();
        let names = |id: &str| {
            let all = r.load();
            let l = all.iter().find(|l| l.project.id == id).unwrap();
            let names = l.project.profiles.iter().map(|p| p.name.clone());
            names.collect::<Vec<_>>()
        };

        // A copy is a whole new table at the end; what was there is as before.
        r.copy("one", "both", "a copy", "new words").unwrap();
        assert!(toml().starts_with(NEW), "{}", toml());
        let a = r.resolve("one/both", None).unwrap().profile;
        let b = r.resolve("one/a copy", None).unwrap().profile;
        assert_eq!((a.models, a.flags), (b.models, b.flags));
        assert_eq!(b.description, "new words");
        // Also one written as tables of its own.
        r.copy("one", "long", "long2", "").unwrap();
        assert_eq!(
            r.resolve("long2", None).unwrap().profile.models[0].ctx,
            Some(7)
        );

        r.rename("one", "a copy", "b.c").unwrap();
        assert!(r.resolve("one/b.c", None).is_ok() && r.resolve("one/a copy", None).is_err());
        r.delete("one", "b.c").unwrap();
        r.delete("one", "long2").unwrap();
        assert_eq!(toml(), NEW);

        r.rename("default", "both", "first").unwrap();
        assert_eq!(names("default"), ["first", "only-old", "bad"]);
        r.copy("default", "first", "again", "").unwrap();
        assert_eq!(r.resolve("again", None).unwrap().blocked_by, [ANY_WATCHED]);
        r.delete("default", "again").unwrap();
        r.delete("default", "bad").unwrap();
        assert_eq!(r.locate("first").unwrap().0, "default");
        assert!(r.locate("bad").is_err());

        assert!(
            r.name_error("one", "BOTH", None)
                .unwrap()
                .contains("already")
        );
        assert!(r.name_error("one", "both", Some("both")).is_none());
        assert!(r.name_error("one", "a/b", None).is_some());
        assert!(r.name_error("one", "", None).is_some());
    }

    #[test]
    fn a_file_that_cannot_be_read_is_not_rewritten() {
        let (d, r) = registry(&[("profiles.json", "{oops")]);
        assert!(r.add("x", &[], "").unwrap_err().contains("profiles.json"));
        let text = std::fs::read_to_string(d.path().join("profiles.json")).unwrap();
        assert_eq!(text, "{oops");
        // And one that is not there yet is made.
        std::fs::remove_file(d.path().join("profiles.json")).unwrap();
        let m = ProfileModel {
            id: "A".into(),
            ctx: Some(4096),
            ..ProfileModel::default()
        };
        r.add("x", &[m], "").unwrap();
        assert_eq!(
            r.resolve("x", None).unwrap().profile.models[0].ctx,
            Some(4096)
        );
    }

    #[test]
    fn import_means_the_same_and_never_overwrites() {
        let good = OLD.replace("\"ctx\": 0", "\"ctx\": 5");
        let (d, r) = registry(&[("profiles.json", &good)]);
        let (file, n) = r.import().unwrap();
        assert_eq!((file, n), (d.path().join("projects/imported.toml"), 3));
        for name in ["both", "only-old", "bad"] {
            let a = r.resolve(&format!("default/{name}"), None).unwrap();
            let b = r.resolve(&format!("imported/{name}"), None).unwrap();
            assert_eq!(a.profile, b.profile);
            assert_eq!(a.blocked_by, b.blocked_by);
        }
        assert!(r.import().unwrap_err().contains("already exists"));
        assert_eq!(
            std::fs::read_to_string(d.path().join("profiles.json")).unwrap(),
            good
        );
    }

    #[test]
    fn the_files_in_this_repository_load() {
        let (_d, r) = registry(&[
            ("profiles.json", include_str!("../../../profiles.json")),
            (
                "projects/novel-foundry.toml",
                include_str!("../../../projects/novel-foundry.toml"),
            ),
        ]);
        let t = r.resolve("foundry-e2b", None).unwrap();
        assert_eq!(
            (t.project.as_str(), t.auto_restart, t.allow_unattended),
            ("novel-foundry", true, false)
        );
        assert_eq!(t.blocked_by, ["shiro"]);
        assert_eq!(t.profile.flags["cache-ram"], "2048");
        assert_eq!(
            r.resolve("foundry-volume", None).unwrap().profile.models[0].ctx,
            Some(81920)
        );
        assert!(!r.resolve("default/foundry-e2b", None).unwrap().auto_restart);
        assert!(r.load().iter().all(|l| l.project.error.is_none()));
    }
}
