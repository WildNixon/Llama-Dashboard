//! Installs, updates, takes back and removes the dashboard. It asks before it changes anything.
use anyhow::{Context, Result, bail, ensure};
use dash_setup::{self as setup, Build, Card, ICON, PROGRAM, SETUP, system};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::Duration,
};

const HELP: &str =
    "llama-dash-setup [install|update|back|uninstall] [--dir DIR] [--yes] [--no-start] [--pause]

  install      install the version beside this program, or update to it
  update       look for a newer version on GitHub or in the Downloads folder
  back         go back to the version before the last update
  uninstall    remove the program; settings, history and projects stay
  --dir DIR    the folder of the dashboard
  --yes        do not ask. A project that uses the card is never interrupted this way
  --no-start   do not start the dashboard afterwards
  --pause      wait for Enter at the end";

#[derive(Default)]
struct Args {
    what: String,
    dir: Option<PathBuf>,
    yes: bool,
    no_start: bool,
    pause: bool,
}

fn args() -> Result<Option<Args>> {
    let mut out = Args::default();
    let mut left = std::env::args_os().skip(1);
    out.pause = left.len() == 0;
    while let Some(a) = left.next() {
        match a.to_str() {
            Some("--help" | "-h") => return Ok(None),
            Some("--yes") => out.yes = true,
            Some("--no-start") => out.no_start = true,
            Some("--pause") => out.pause = true,
            Some("--dir") => {
                let dir = left.next().context("--dir needs a folder")?;
                out.dir = Some(std::path::absolute(dir)?);
            }
            Some(w @ ("install" | "update" | "back" | "uninstall")) if out.what.is_empty() => {
                out.what = w.into();
            }
            _ => bail!("unknown argument {}\n\n{HELP}", a.to_string_lossy()),
        }
    }
    Ok(Some(out))
}

fn main() -> ExitCode {
    let args = match args() {
        Ok(Some(a)) => a,
        Ok(None) => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            eprintln!("{e:#}");
            return ExitCode::from(2);
        }
    };
    println!("Llama Dashboard setup\n");
    let done = run(&args);
    if let Err(e) = &done {
        eprintln!("\nNot done: {e:#}");
    }
    if args.pause {
        line("\nPress Enter to close.");
    }
    match done {
        Ok(left) => {
            // Not before the wait: Windows deletes no program that still runs.
            if let Some(us) = left {
                _ = system::delete_later(&us);
            }
            ExitCode::SUCCESS
        }
        Err(_) => ExitCode::FAILURE,
    }
}

/// Gives back this program's own file when it has to go.
fn run(args: &Args) -> Result<Option<PathBuf>> {
    let here = setup::parent_of(&std::env::current_exe()?)?;
    let what = match args.what.as_str() {
        "" => choose(&here)?,
        w => w,
    };
    match what {
        "install" => {
            let build = setup::package(&here)?;
            let build = build.context("there is no version beside this program to install")?;
            let to = match &args.dir {
                Some(d) => d.clone(),
                None => where_to(&here, args.yes)?,
            };
            install(&here, &build, &to, args)
        }
        "update" => update(&installed_in(args, &here)?, args),
        "back" => back(&installed_in(args, &here)?, args),
        "uninstall" => return uninstall(&installed_in(args, &here)?, args),
        _ => Ok(()),
    }?;
    Ok(None)
}

/// A double-click installs what lies beside this program. The installed copy asks what to do.
fn choose(here: &Path) -> Result<&'static str> {
    let is = setup::installed(here);
    let beside = setup::package(here)?;
    if beside.is_some_and(|b| is.as_ref().is_none_or(|i| i.run != b.run)) {
        return Ok("install");
    }
    let is = is.context("unpack the whole zip, then start this program again")?;
    println!(
        "Version {} is installed in {}.\n",
        is.name(),
        here.display()
    );
    println!("  1  Look for an update\n  2  Go back to the version before\n  3  Uninstall");
    Ok(match line("\nNumber, or Enter to leave: ").as_deref() {
        Some("1") => "update",
        Some("2") => "back",
        Some("3") => "uninstall",
        _ => "leave",
    })
}

/// None when nobody can answer.
fn line(ask: &str) -> Option<String> {
    print!("{ask}");
    _ = std::io::stdout().flush();
    let mut text = String::new();
    match std::io::stdin().read_line(&mut text) {
        Ok(1..) => Some(text.trim().to_string()),
        _ => None,
    }
}

/// Enter means what `usual` says. When nobody can answer, nothing is done.
fn agreed(ask: &str, usual: bool) -> bool {
    let hint = if usual { "[Y/n]" } else { "[y/N]" };
    match line(&format!("{ask} {hint} ")) {
        None => false,
        Some(t) if t.is_empty() => usual,
        Some(t) => is_yes(&t),
    }
}

fn is_yes(text: &str) -> bool {
    ["y", "yes"].contains(&text.to_lowercase().as_str())
}

fn installed_in(args: &Args, here: &Path) -> Result<PathBuf> {
    let here = setup::installed(here).map(|_| here.to_path_buf());
    let dir = args.dir.clone().or(here).or_else(system::registered);
    let dir = dir.context("the dashboard is not installed")?;
    ensure!(
        setup::installed(&dir).is_some(),
        "no dashboard that setup installed is in {}",
        dir.display()
    );
    Ok(dir)
}

/// The folder of the dashboard that is there, so that settings and history go on. Else a new one.
fn where_to(here: &Path, yes: bool) -> Result<PathBuf> {
    if let Some(dir) = system::registered().filter(|d| d.is_dir()) {
        return Ok(dir);
    }
    let drives = ('C'..='Z').map(|c| PathBuf::from(format!(r"{c}:\llama-dashboard")));
    let mut all: Vec<PathBuf> = drives.filter(|d| setup::is_dashboard(d)).collect();
    if !all.iter().any(|d| setup::same_folder(d, here)) {
        // It may only have been tried where it was unpacked. With the old dashboard in it, it is the real one.
        if here.join("launcher.py").is_file() {
            all.insert(0, here.into());
        } else if here.join("config.json").is_file() {
            all.push(here.into());
        }
    }
    for other in all.iter().skip(1) {
        println!("There is also a dashboard in {}.", other.display());
    }
    let found = all.into_iter().next();
    let dir = match found {
        Some(d) => {
            println!("Your dashboard is in {}.", d.display());
            println!("Installing there keeps its settings and history.\n");
            d
        }
        None => {
            let apps = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?;
            PathBuf::from(apps).join(r"Programs\Llama Dashboard")
        }
    };
    if yes {
        return Ok(dir);
    }
    println!("Install into: {}", dir.display());
    loop {
        let said = line("Enter for this folder, or type another one: ");
        let said = said.context("nothing was changed")?;
        if said.is_empty() || is_yes(&said) {
            return Ok(dir);
        }
        let other = Path::new(said.trim_matches('"'));
        if other.is_absolute() {
            return Ok(other.into());
        }
        println!("Type the whole path, for example {}", dir.display());
    }
}

fn install(from: &Path, build: &Build, to: &Path, args: &Args) -> Result<()> {
    setup::may_use(to)?;
    if let Some(is) = setup::installed(to) {
        println!("Installed: {}\nThis one:  {}\n", is.name(), build.name());
        if build.run < is.run && !args.yes && !agreed("This one is older. Install it?", false) {
            bail!("nothing was changed");
        }
    }
    put(from, build, to, args)
}

/// Closes the dashboard, changes the files, and starts it again.
fn put(from: &Path, build: &Build, to: &Path, args: &Args) -> Result<()> {
    let program = to.join(PROGRAM);
    // Before anything is closed: a version that does not even start is not installed.
    let new = says(&from.join(PROGRAM)).context("the new version does not start on this PC")?;
    let form = |said: &str| setup::history_form(said).unwrap_or(0);
    let newer_history = says(&program).is_ok_and(|now| form(&now) > form(&new));
    if newer_history && to.join("dash.db").is_file() {
        println!(
            "That version cannot read the history as it is now. It would only start after you"
        );
        println!("move dash.db out of {}.", to.display());
        if args.yes || !agreed("Install it all the same?", false) {
            bail!("nothing was changed");
        }
    }
    let ran = close(to, &program, args)?;
    let done = setup::install(from, build, to);
    if done.is_err() && ran {
        start(to);
    }
    let done = done?;
    let links = links(to);
    if let Err(e) = &links {
        println!("The program is installed, but a shortcut is missing: {e:#}");
    }
    system::register(&system::Entry {
        dir: to,
        version: &build.version,
    })?;
    println!("Installed {} in {}.", build.name(), to.display());
    if links.is_ok() {
        println!("It is in the Start menu and on the desktop as \"Llama Dashboard\".");
    }
    for (file, new) in done.kept {
        println!(
            "You have changed {file}, so it stays as it is. The new one is {}.",
            new.display()
        );
    }
    let wanted = ran || args.yes || agreed("\nStart the dashboard now?", true);
    if wanted && !args.no_start {
        // The old dashboard on the same port, or one from another folder.
        if setup::ask(setup::port(to), "/api/ping").is_some() {
            println!(
                "Another dashboard is still running. Close its window, then start Llama Dashboard."
            );
        } else if !start(to) {
            println!("Start it with {}.", program.display());
        }
    }
    Ok(())
}

/// What a dashboard program answers to `--version`.
fn says(program: &Path) -> Result<String> {
    let out = Command::new(program).arg("--version").output()?;
    ensure!(out.status.success(), "it ended with {}", out.status);
    Ok(String::from_utf8_lossy(&out.stdout).into())
}

/// Whether it ran.
fn close(to: &Path, program: &Path, args: &Args) -> Result<bool> {
    if !system::is_running(program)? {
        return Ok(false);
    }
    // One that has just started needs a moment before it answers.
    let mut card = setup::card(setup::port(to));
    for _ in 0..10 {
        if card != Card::Unknown || !system::is_running(program)? {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        card = setup::card(setup::port(to));
    }
    let ask = match card {
        Card::Free => None,
        Card::Busy(p) => Some(format!(
            "{p} is using the card through the dashboard. Its run would be cut short."
        )),
        Card::Unknown => {
            Some("The dashboard runs but does not say whether a project is using the card.".into())
        }
    };
    if let Some(ask) = ask {
        println!("{ask}");
        if args.yes || !agreed("Close the dashboard anyway?", false) {
            bail!("the dashboard may be in use. Nothing was changed; try again later");
        }
    }
    println!("Closing the dashboard. Loaded models go on running.");
    system::end(program)
}

fn start_menu_link() -> Result<PathBuf> {
    Ok(system::start_menu()?.join("Llama Dashboard.lnk"))
}

fn start(to: &Path) -> bool {
    let link = start_menu_link().ok().filter(|l| l.is_file());
    system::open(&link.unwrap_or_else(|| to.join(PROGRAM)).to_string_lossy())
}

fn links(to: &Path) -> Result<()> {
    let (program, icon) = (to.join(PROGRAM), to.join(ICON));
    for file in [
        start_menu_link()?,
        system::desktop()?.join("Llama Dashboard.lnk"),
    ] {
        system::shortcut(&system::Shortcut {
            file,
            program: &program,
            args: "--app",
            about: "Start llama.cpp, load models and see what they do",
            icon: &icon,
            minimized: true,
        })?;
    }
    system::shortcut(&system::Shortcut {
        file: system::start_menu()?.join("Update Llama Dashboard.lnk"),
        program: &to.join(SETUP),
        args: "update --pause",
        about: "Look for a newer version",
        icon: &icon,
        minimized: false,
    })
}

fn back(dir: &Path, args: &Args) -> Result<()> {
    let last = setup::previous(dir);
    let build = setup::package(&last)?.context("there is no earlier version to go back to")?;
    let is = setup::installed(dir).unwrap_or_default();
    println!("Installed: {}\nBefore it: {}\n", is.name(), build.name());
    if !args.yes && !agreed("Go back to the one before?", true) {
        bail!("nothing was changed");
    }
    // The installation puts the present version where this one lies.
    let temp = Temp::new()?;
    for f in build.files.iter().map(String::as_str).chain([setup::BUILD]) {
        let to = temp.0.join(f);
        std::fs::create_dir_all(setup::parent_of(&to)?)?;
        std::fs::copy(last.join(f), to)?;
    }
    put(&temp.0, &build, dir, args)
}

fn uninstall(dir: &Path, args: &Args) -> Result<Option<PathBuf>> {
    println!("This removes the program from {}.", dir.display());
    println!("Your settings, history, projects and models stay.\n");
    if !args.yes && !agreed("Uninstall Llama Dashboard?", false) {
        bail!("nothing was changed");
    }
    close(dir, &dir.join(PROGRAM), args)?;
    // Another copy, installed later, keeps its shortcuts.
    if system::registered().is_none_or(|d| setup::same_folder(&d, dir)) {
        for link in [
            system::desktop()?.join("Llama Dashboard.lnk"),
            start_menu_link()?,
            system::start_menu()?.join("Update Llama Dashboard.lnk"),
        ] {
            _ = std::fs::remove_file(link);
        }
        _ = std::fs::remove_dir(system::start_menu()?);
        system::unregister()?;
    }
    let us = std::env::current_exe()?;
    let mut left = None;
    for file in setup::remove(dir) {
        if setup::same_folder(&file, &us) {
            left = Some(file);
        } else {
            println!("Could not delete {}.", file.display());
        }
    }
    println!("Uninstalled. What is yours is still in {}.", dir.display());
    Ok(left)
}

/// A folder that goes when we do.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Result<Self> {
        let name = format!("llama-dash-setup-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        _ = std::fs::remove_dir_all(&self.0);
    }
}

fn update(dir: &Path, args: &Args) -> Result<()> {
    let is = setup::installed(dir).unwrap_or_default();
    println!("Installed: {}", is.name());
    let temp = Temp::new()?;
    let new = temp.0.join("new");
    std::fs::create_dir(&new)?;
    println!("Looking on GitHub ...");
    let got = match from_github(&is, &new) {
        Ok(got) => {
            if !got {
                println!("This is the newest version there.");
            }
            got
        }
        Err(e) => {
            println!("GitHub: {e:#}.");
            // What a broken download left behind.
            std::fs::remove_dir_all(&new)?;
            std::fs::create_dir(&new)?;
            false
        }
    };
    if !got && !from_downloads(&is, &new)? {
        println!("No newer llama-dash zip is in your Downloads folder.\n");
        if !is.repository.is_empty() {
            println!("To look yourself: sign in to GitHub, open the newest green run on");
            println!("https://github.com/{}/actions", is.repository);
            println!("download llama-dash under Artifacts, then start this again.");
        }
        return Ok(());
    }
    let build = setup::package(&new)?.context("the download is not a version of the dashboard")?;
    ensure!(
        is.repository.is_empty() || build.repository == is.repository,
        "the download comes from {}, not from {}",
        build.repository,
        is.repository
    );
    println!("Found:     {}\n", build.name());
    if !args.yes && !agreed("Update now?", true) {
        bail!("nothing was changed");
    }
    // The new version knows best how it is installed. It comes with its own setup program.
    let mut next = Command::new(new.join(SETUP));
    next.arg("install").arg("--dir").arg(dir);
    next.args(args.yes.then_some("--yes"));
    next.args(args.no_start.then_some("--no-start"));
    ensure!(next.status()?.success(), "the update was not installed");
    Ok(())
}

/// With GitHub's own program, which keeps the user's login. Setup never sees it.
fn from_github(is: &Build, to: &Path) -> Result<bool> {
    ensure!(
        !is.repository.is_empty(),
        "this version does not say where it comes from"
    );
    let gh = |args: &[&str]| -> Result<String> {
        let mut c = Command::new("gh");
        c.args(args)
            .args(["-R", &is.repository])
            .env("GH_PROMPT_DISABLED", "1");
        let out = c.stdin(Stdio::null()).output();
        let out = out.context("the program gh is not installed (https://cli.github.com)")?;
        let why = String::from_utf8_lossy(&out.stderr);
        ensure!(
            out.status.success(),
            "{}",
            why.lines().next().unwrap_or("gh failed").trim()
        );
        Ok(String::from_utf8_lossy(&out.stdout).into())
    };
    let fields = "databaseId,number,headBranch,conclusion";
    let list = gh(&[
        "run", "list", "-w", "CI", "-s", "success", "-L", "50", "--json", fields,
    ])?;
    let Some((id, number)) = setup::newer_run(&list, is)? else {
        return Ok(false);
    };
    println!("Downloading build {number} ...");
    let (id, dir) = (id.to_string(), to.to_string_lossy());
    gh(&["run", "download", &id, "-n", "llama-dash", "-D", &dir])?;
    Ok(true)
}

/// The newest zip, when it holds a newer version.
fn from_downloads(is: &Build, to: &Path) -> Result<bool> {
    let files = std::fs::read_dir(system::downloads()?)?.flatten();
    let zips = files.filter(|f| {
        let name = f.file_name().to_string_lossy().to_lowercase();
        name.starts_with("llama-dash") && name.ends_with(".zip")
    });
    let Some(zip) = zips.max_by_key(|f| f.metadata().and_then(|m| m.modified()).ok()) else {
        return Ok(false);
    };
    // Windows' own, which also reads zip files. A path inside the zip cannot lead out of the folder.
    let tar = PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default());
    let tar = tar.join(r"System32\tar.exe");
    let done = Command::new(tar)
        .arg("-xf")
        .arg(zip.path())
        .arg("-C")
        .arg(to)
        .status()?;
    ensure!(
        done.success(),
        "{} cannot be unpacked",
        zip.path().display()
    );
    let newer = setup::package(to)?.is_some_and(|b| b.run > is.run);
    if newer {
        println!("Using {}.", zip.path().display());
    }
    Ok(newer)
}
