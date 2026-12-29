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

mod edit;
pub(crate) use edit::Change;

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
        let (l, name) = which(&all, name)?;
        l.target(name)
    }

    /// The project and name that `key` means: `project/name`, or a bare name. A profile that cannot be used is found
    /// too, so that it can still be renamed or deleted.
    pub fn locate(&self, key: &str) -> Result<(String, String), String> {
        let all = self.load();
        let (l, name) = which(&all, key)?;
        if !l.has(name) {
            return Err(l.missing(name));
        }
        Ok((l.project.id.clone(), name.into()))
    }

    /// Why `name` cannot be the name of a profile in `project`. `but` is the profile being renamed.
    pub fn name_error(&self, project: &str, name: &str, but: Option<&str>) -> Option<String> {
        let fine = |c: char| c.is_alphanumeric() || " -_.".contains(c);
        if name.is_empty() || name.chars().count() > 40 || !name.chars().all(fine) {
            return Some(
                "Use 1 to 40 letters, numbers, spaces, hyphens, underscores or dots.".into(),
            );
        }
        let all = self.load();
        let mut others = all
            .iter()
            .filter(|l| l.project.id == project)
            .flat_map(|l| &l.project.profiles)
            .filter(|p| Some(p.name.as_str()) != but);
        others
            .any(|p| p.name.to_lowercase() == name.to_lowercase())
            .then(|| format!("There is already a profile named '{name}'."))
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
        let change = Change::Settings {
            profile: &t.profile.name,
            model,
            ctx,
            slots,
        };
        self.rewrite(t.file.as_ref().unwrap_or(&self.json), &change)?;
        Ok(true)
    }

    /// Changes the profiles in the project's file.
    pub(crate) fn change(&self, project: &str, change: &Change) -> Result<(), String> {
        let all = self.load();
        let file = all
            .iter()
            .find(|l| l.project.id == project)
            .and_then(|l| l.file.as_ref());
        match file {
            Some(file) => self.rewrite(file, change),
            None if project == DEFAULT_PROJECT => self.rewrite(&self.json, change),
            None => Err(format!("There is no project named '{project}'.")),
        }
    }

    /// A file that cannot be read is left alone. Only adding to profiles.json makes it when it is not there.
    fn rewrite(&self, path: &Path, change: &Change) -> Result<(), String> {
        let shown = path.file_name().unwrap_or_default().to_string_lossy();
        let text = match util::read_text(path) {
            Err(e)
                if e.kind() == std::io::ErrorKind::NotFound
                    && matches!(change, Change::Add { .. }) =>
            {
                "{}".into()
            }
            r => r.map_err(|e| format!("{shown} could not be read: {e}"))?,
        };
        let new = if path == self.json {
            edit::json(&text, change)
        } else {
            edit::toml(&text, change)
        }
        .map_err(|e| format!("{shown}: {e}"))?;
        util::write_whole(path, &new).map_err(|e| format!("{shown} could not be written: {e}"))?;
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
        let toml = edit::imported(&loaded);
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
    fn has(&self, name: &str) -> bool {
        self.project.profiles.iter().any(|p| p.name == name)
    }

    fn missing(&self, name: &str) -> String {
        let p = &self.project;
        let names: Vec<&str> = p.profiles.iter().map(|x| x.name.as_str()).collect();
        match &p.error {
            Some(e) => format!(
                "There is no profile named '{name}' in project {}: {e}",
                p.id
            ),
            None => format!(
                "There is no profile named '{name}' in project {}. It has: {}.",
                p.id,
                list(&names)
            ),
        }
    }

    fn target(&self, name: &str) -> Result<Target, String> {
        let p = &self.project;
        if let Some(e) = self.errors.get(name) {
            return Err(format!("Profile '{name}': {e}"));
        }
        let Some(profile) = p.profiles.iter().find(|x| x.name == name) else {
            return Err(self.missing(name));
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

/// The project that `key` means, and the profile's name in it: `project/name`, or a name that only one project has.
/// The name in front of a `/` is taken at its word, so the project need not have such a profile.
fn which<'a, 'k>(all: &'a [Loaded], key: &'k str) -> Result<(&'a Loaded, &'k str), String> {
    if let Some((id, name)) = key.split_once('/')
        && let Some(l) = all.iter().find(|l| l.project.id == id)
    {
        return Ok((l, name));
    }
    let mut found: Vec<&Loaded> = all
        .iter()
        .filter(|l| l.file.is_some() && l.has(key))
        .collect();
    if found.is_empty() {
        found = all.iter().filter(|l| l.has(key)).collect();
    }
    match found.as_slice() {
        [one] => Ok((one, key)),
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
                "There is no profile named '{key}' in profiles.json or the projects folder. Known: {}.{}{}",
                list(&names),
                if broken.is_empty() { "" } else { " " },
                broken.join(" ")
            ))
        }
        many => {
            let choices: Vec<String> = many
                .iter()
                .map(|l| format!("{}/{key}", l.project.id))
                .collect();
            let choices: Vec<&str> = choices.iter().map(String::as_str).collect();
            Err(format!(
                "Several projects have a profile named '{key}'. Use one of: {}.",
                list(&choices)
            ))
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) const OLD: &str = r#"{
  "both": {"description": "old", "models": [{"id": "A", "role": "w", "ctx": 4096, "slots": 1}], "refuse_if_shiro_running": true},
  "only-old": {"models": [{"id": "A", "flags": {"mlock": true, "ub": 256}}, {"id": "B"}], "models_max": 3, "load_timeout_s": 60},
  "bad": {"models": [{"id": "A", "ctx": 0}]}
}"#;
    pub(super) const NEW: &str = r#"# mine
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

    pub(super) fn registry(files: &[(&str, &str)]) -> (tempfile::TempDir, Registry) {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("projects")).unwrap();
        files
            .iter()
            .for_each(|(n, t)| std::fs::write(d.path().join(n), t).unwrap());
        let r = Registry::new(d.path());
        (d, r)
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
