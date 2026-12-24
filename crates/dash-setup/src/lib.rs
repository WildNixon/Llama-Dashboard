//! Puts the files of a package into the dashboard's folder, and takes them out again. Settings, history and project files
//! that the user has changed are never touched. Nothing here asks the user or talks to Windows.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    net::{Ipv4Addr, TcpStream},
    path::{Component, Path, PathBuf},
    time::Duration,
};

pub mod system;

pub const PROGRAM: &str = "llama-dash.exe";
pub const SETUP: &str = "llama-dash-setup.exe";
pub const ICON: &str = "llama-dash.ico";
/// In a package: what it is, and every file in it.
pub const BUILD: &str = "build.json";
/// In the dashboard's folder: what setup remembers.
const OURS: &str = "setup";
const PROJECTS: &str = "projects/";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Build {
    pub version: String,
    /// The number of the run on GitHub. A later one is newer. 0 when it is not known.
    pub run: u64,
    pub commit: String,
    pub branch: String,
    /// `owner/name`.
    pub repository: String,
    /// Relative, with `/`.
    pub files: Vec<String>,
}

impl Build {
    pub fn name(&self) -> String {
        match self.run {
            0 => self.version.clone(),
            n => format!("{} (build {n})", self.version),
        }
    }

    fn program_files(&self) -> impl Iterator<Item = &String> {
        self.files.iter().filter(|f| !f.starts_with(PROJECTS))
    }
}

/// The package in this folder. None when there is none.
pub fn package(dir: &Path) -> Result<Option<Build>> {
    let Some(build) = read(&dir.join(BUILD))? else {
        return Ok(None);
    };
    ensure!(
        build.files.iter().any(|f| f == PROGRAM),
        "{BUILD} does not name {PROGRAM}"
    );
    for f in &build.files {
        ensure!(is_inside(f), "{BUILD} names a file outside its folder: {f}");
        ensure!(
            dir.join(f).is_file(),
            "{f} is missing. Unpack the whole zip, not only the setup program."
        );
    }
    Ok(Some(build))
}

pub fn installed(dir: &Path) -> Option<Build> {
    read(&dir.join(OURS).join("installed.json")).ok().flatten()
}

fn read(file: &Path) -> Result<Option<Build>> {
    let text = match fs::read_to_string(file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        t => t.with_context(|| file.display().to_string())?,
    };
    let build = serde_json::from_str(&text).with_context(|| file.display().to_string())?;
    Ok(Some(build))
}

/// Only plain names below the folder. A colon would name a drive or a hidden stream.
fn is_inside(name: &str) -> bool {
    let plain = |c| matches!(c, Component::Normal(_));
    !name.is_empty() && !name.contains([':', '\\']) && Path::new(name).components().all(plain)
}

/// Whether setup may use this folder: a new or empty one, or one with a dashboard in it.
pub fn may_use(dir: &Path) -> Result<()> {
    ensure!(dir.is_absolute(), "{} is not a full path", dir.display());
    ensure!(
        dir.parent().is_some(),
        "{} is a whole drive. Name a folder.",
        dir.display()
    );
    let mut inside = match fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        d => d.with_context(|| dir.display().to_string())?,
    };
    ensure!(
        is_dashboard(dir) || inside.all(|f| f.is_ok_and(|f| f.file_name() == OURS)),
        "{} holds other things. Name an empty folder, or the one of your dashboard.",
        dir.display()
    );
    Ok(())
}

pub fn is_dashboard(dir: &Path) -> bool {
    dir.join(PROGRAM).is_file()
        || dir.join("launcher.py").is_file()
        || (dir.join("config.json").is_file()
            && (dir.join("models.ini").is_file() || dir.join("dash.db").is_file()))
}

/// What the user should hear about an installation.
#[derive(Debug, Default, PartialEq)]
pub struct Done {
    /// Project files the user has changed. The package's own lies beside them, in the second path.
    pub kept: Vec<(String, PathBuf)>,
}

/// Puts a package into the folder. When a file cannot be replaced, everything is as before.
pub fn install(from: &Path, build: &Build, to: &Path) -> Result<Done> {
    let ours = to.join(OURS);
    fs::create_dir_all(&ours).with_context(|| format!("cannot write to {}", to.display()))?;
    let old = installed(to);
    let in_place = same_folder(from, to);
    if !in_place {
        let kept = keep_present(to, build, old.as_ref())?;
        replace(from, build, to)?;
        if let Some(kept) = kept {
            let last = previous(to);
            if last.exists() {
                fs::remove_dir_all(&last).with_context(|| last.display().to_string())?;
            }
            fs::rename(&kept, &last).with_context(|| last.display().to_string())?;
        }
    }
    // In place, nobody knows whether the user has changed them already. Not remembered, they count as the user's.
    let done = match in_place {
        true => Done::default(),
        false => projects(from, build, to)?,
    };
    let mut now = build.clone();
    // A file that the new version no longer has. After going back to a version without setup, setup itself stays.
    for f in old.iter().flat_map(|o| o.program_files()) {
        if !is_inside(f) || build.files.contains(f) {
            continue;
        }
        if [SETUP, ICON].contains(&f.as_str()) {
            now.files.push(f.clone());
        } else {
            _ = fs::remove_file(to.join(f));
        }
    }
    write_build(&ours.join("installed.json"), &now)?;
    // Only a package has this one. Left here by a zip unpacked into this folder, it would be installed again.
    _ = fs::remove_file(to.join(BUILD));
    Ok(done)
}

pub fn same_folder(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn write_build(file: &Path, build: &Build) -> Result<()> {
    fs::write(file, serde_json::to_string_pretty(build)?)
        .with_context(|| file.display().to_string())
}

pub fn previous(dir: &Path) -> PathBuf {
    dir.join(OURS).join("previous")
}

/// Copies what is about to be replaced, as a package of its own, for "go back". None when there is nothing to keep: no
/// program yet, or the same version again, which must not push out the one before it.
fn keep_present(to: &Path, new: &Build, old: Option<&Build>) -> Result<Option<PathBuf>> {
    if old.is_some_and(|o| o.run != 0 && o.run == new.run) {
        return Ok(None);
    }
    let known = old.map(|o| o.files.as_slice()).unwrap_or_default();
    let mut files: Vec<String> = known.iter().chain(&new.files).cloned().collect();
    files.sort();
    files.dedup();
    files.retain(|f| is_inside(f) && !f.starts_with(PROJECTS) && to.join(f).is_file());
    if !files.iter().any(|f| f == PROGRAM) {
        return Ok(None);
    }
    let next = to.join(OURS).join("previous.new");
    _ = fs::remove_dir_all(&next);
    for f in &files {
        copy(&to.join(f), &next.join(f))?;
    }
    let build = Build {
        files,
        ..old.cloned().unwrap_or(Build {
            version: "the version before setup".into(),
            ..Build::default()
        })
    };
    write_build(&next.join(BUILD), &build)?;
    Ok(Some(next))
}

fn copy(from: &Path, to: &Path) -> Result<()> {
    if let Some(dir) = to.parent() {
        fs::create_dir_all(dir).with_context(|| dir.display().to_string())?;
    }
    fs::copy(from, to).with_context(|| format!("cannot write {}", to.display()))?;
    Ok(())
}

fn with_end(file: &Path, end: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(end);
    name.into()
}

/// A program that runs can be renamed but not overwritten, so each old file steps aside first.
fn replace(from: &Path, build: &Build, to: &Path) -> Result<()> {
    let files: Vec<PathBuf> = build.program_files().map(|f| to.join(f)).collect();
    // The slow part, and the one that needs space, comes while nothing has changed yet.
    let copied = build
        .program_files()
        .zip(&files)
        .try_for_each(|(f, target)| copy(&from.join(f), &with_end(target, ".new")));
    let mut moved: Vec<(&PathBuf, bool)> = vec![];
    let result = copied.and_then(|()| {
        for target in &files {
            let old = with_end(target, ".old");
            _ = fs::remove_file(&old);
            let had = target.exists();
            if had {
                fs::rename(target, &old)
                    .with_context(|| format!("cannot replace {}", target.display()))?;
            }
            moved.push((target, had));
            fs::rename(with_end(target, ".new"), target)
                .with_context(|| format!("cannot write {}", target.display()))?;
        }
        Ok(())
    });
    if result.is_err() {
        for (target, had) in moved.iter().rev() {
            _ = fs::remove_file(target);
            if *had {
                _ = fs::rename(with_end(target, ".old"), target);
            }
        }
    }
    for target in &files {
        _ = fs::remove_file(with_end(target, ".new"));
        // Fails for a program that still runs. The next installation takes it away.
        if target.exists() {
            _ = fs::remove_file(with_end(target, ".old"));
        }
    }
    result
}

/// A project file is the user's as soon as it differs from the one we brought.
fn projects(from: &Path, build: &Build, to: &Path) -> Result<Done> {
    let mut done = Done::default();
    let brought = to.join(OURS);
    for f in build.files.iter().filter(|f| f.starts_with(PROJECTS)) {
        let new = fs::read(from.join(f)).with_context(|| f.clone())?;
        let (target, last) = (to.join(f), brought.join(f));
        let beside = with_end(&last, ".new");
        _ = fs::remove_file(&beside);
        let (now, was) = (fs::read(&target).ok(), fs::read(&last).ok());
        let theirs = match (&now, &was) {
            (None, None) => false,
            // Deleted by the user.
            (None, Some(_)) => true,
            (Some(now), was) => *now != new && was.as_ref() != Some(now),
        };
        if !theirs {
            copy(&from.join(f), &target)?;
        }
        if theirs && now.is_some() {
            // Said once for each new text, not at every update.
            if was.as_ref() != Some(&new) {
                copy(&from.join(f), &beside)?;
                done.kept.push((f.clone(), beside));
            }
        }
        copy(&from.join(f), &last)?;
    }
    Ok(done)
}

/// Takes the program away. Settings, history and projects stay. Gives back what could not be deleted.
pub fn remove(dir: &Path) -> Vec<PathBuf> {
    let mut left = vec![];
    let build = installed(dir).unwrap_or_default();
    let mut folders = vec![];
    for f in build.program_files().filter(|f| is_inside(f)) {
        let file = dir.join(f);
        _ = fs::remove_file(with_end(&file, ".old"));
        if fs::remove_file(&file).is_err() && file.exists() {
            left.push(file);
        }
        folders.extend(Path::new(f).ancestors().skip(1).map(|p| dir.join(p)));
    }
    _ = fs::remove_file(dir.join(BUILD));
    _ = fs::remove_dir_all(dir.join(OURS));
    folders.sort_by_key(|p| std::cmp::Reverse(p.as_os_str().len()));
    for folder in folders.iter().filter(|p| *p != dir) {
        // Only when it is empty.
        _ = fs::remove_dir(folder);
    }
    left
}

/// The newest green run in the answer of `gh run list`, when it is newer than ours.
pub fn newer_run(list: &str, ours: &Build) -> Result<Option<(u64, u64)>> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Run {
        database_id: u64,
        number: u64,
        head_branch: String,
        conclusion: String,
    }
    let runs: Vec<Run> = serde_json::from_str(list).context("the answer of gh")?;
    Ok(runs
        .into_iter()
        .filter(|r| r.conclusion == "success" && r.number > ours.run)
        .filter(|r| r.head_branch == ours.branch || r.head_branch == "main")
        .map(|r| (r.number, r.database_id))
        .max()
        .map(|(number, id)| (id, number)))
}

/// A short question to a dashboard on this PC. None when none answers.
pub fn ask(port: u16, path: &str) -> Option<serde_json::Value> {
    let limit = Duration::from_secs(3);
    let to = (Ipv4Addr::LOCALHOST, port).into();
    let mut s = TcpStream::connect_timeout(&to, Duration::from_millis(500)).ok()?;
    s.set_read_timeout(Some(limit)).ok()?;
    s.set_write_timeout(Some(limit)).ok()?;
    let ask = format!("GET {path} HTTP/1.0\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    s.write_all(ask.as_bytes()).ok()?;
    let mut answer = vec![];
    s.take(8 << 20).read_to_end(&mut answer).ok()?;
    let text = String::from_utf8_lossy(&answer);
    let (head, body) = text.split_once("\r\n\r\n")?;
    if head.split(' ').nth(1) != Some("200") {
        return None;
    }
    serde_json::from_str(body).ok()
}

pub fn port(dir: &Path) -> u16 {
    let port = || {
        let text = fs::read_to_string(dir.join("config.json")).ok()?;
        let v: serde_json::Value =
            serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
        v["dashboard_port"].as_u64()?.try_into().ok()
    };
    port().unwrap_or(8780)
}

#[derive(Debug, PartialEq)]
pub enum Card {
    Free,
    /// The project that uses it.
    Busy(String),
    /// The dashboard does not answer.
    Unknown,
}

/// Whether a project uses the card through this dashboard now.
pub fn card(port: u16) -> Card {
    let Some(state) = ask(port, "/api/state") else {
        return Card::Unknown;
    };
    match state["lease"].get("holder") {
        None => Card::Unknown,
        Some(h) if h.is_null() => Card::Free,
        Some(h) => Card::Busy(h["project"].as_str().unwrap_or("a project").into()),
    }
}

/// The form of the history that a program writes, from its answer to `--version`. None for one that does not say.
pub fn history_form(said: &str) -> Option<u32> {
    let (_, rest) = said.split_once("(history ")?;
    rest.split_once(')')?.0.parse().ok()
}

pub fn parent_of(program: &Path) -> Result<PathBuf> {
    match program.parent() {
        Some(p) => Ok(p.into()),
        None => bail!("{} has no folder", program.display()),
    }
}
