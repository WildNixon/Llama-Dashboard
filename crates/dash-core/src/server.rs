//! Starting, stopping and adopting llama-server, and loading models. Everything here runs inside the supervisor's
//! queue, except the reading helpers.
use crate::{
    app::{Act, App, Fail},
    live::Active,
    util,
};
use dash_engine::client::HttpError;
use dash_types::Phase;
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

const START_LIMIT: Duration = Duration::from_secs(45);
/// The user's Stop has to answer within 5 s, with time left to read the new state.
pub const STOP_LIMIT: Duration = Duration::from_millis(3800);
/// A stop inside another action may take as long as the driver needs to let go of the card.
pub const CHANGE_LIMIT: Duration = Duration::from_secs(20);

pub struct StartSpec {
    pub engine: String,
    pub exe: PathBuf,
    pub preset: PathBuf,
    pub models_max: u32,
}

pub struct Started {
    pub pid: u32,
    pub already: bool,
}

impl App {
    /// The router answers and says it is one.
    pub(crate) async fn router_alive(&self, limit: Duration) -> bool {
        if !util::port_open(
            &self.cfg.host,
            self.cfg.router_port,
            Duration::from_millis(300),
        )
        .await
        {
            return false;
        }
        match tokio::time::timeout(limit, self.router.props(None)).await {
            Ok(Ok(v)) => v.get("role").and_then(|r| r.as_str()) == Some("router"),
            _ => false,
        }
    }

    /// The process listening on a port, with its name and whether it is llama-server.
    pub(crate) async fn owner(&self, port: u16) -> Option<(u32, String, bool)> {
        self.os(move |s| {
            let pid = *s.listeners().get(&port)?;
            let name = s
                .processes()
                .get(&pid)
                .map_or_else(|| "another program".to_string(), |p| p.name.clone());
            let llama = s.is_llama(&name);
            Some((pid, name, llama))
        })
        .await
        .flatten()
    }

    async fn is_llama(&self, pid: u32) -> bool {
        let look = move |s: &dyn dash_platform::Platform| {
            s.processes().get(&pid).is_some_and(|p| s.is_llama(&p.name))
        };
        self.os(look).await == Some(true)
    }

    fn adopt(&self, pid: u32) {
        let mut l = self.live();
        if l.phase != Phase::Running || l.pid != Some(pid) {
            l.phase = Phase::Running;
            l.pid = Some(pid);
            l.message.clear();
            l.started_at = None;
            l.responsive = true;
        }
        drop(l);
        self.write_pid(pid);
    }

    fn write_pid(&self, pid: u32) {
        if let Err(e) = std::fs::write(self.pid_path(), pid.to_string()) {
            self.log(&format!("router.pid: {e}"));
        }
    }

    /// Finds the server a former dashboard left running, and what was set up on it.
    pub(crate) async fn adopt_at_boot(&self) {
        let ours: Option<u32> = std::fs::read_to_string(self.pid_path())
            .ok()
            .and_then(|t| t.trim().parse().ok());
        // A dashboard that died while starting the server left one that will answer soon.
        let begun = Instant::now();
        while let Some(pid) = ours
            && begun.elapsed() < Duration::from_secs(10)
            && !self.router_alive(Duration::from_millis(1500)).await
            && self.is_llama(pid).await
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let owner = if self.router_alive(Duration::from_millis(1500)).await {
            self.owner(self.cfg.router_port)
                .await
                .filter(|o| o.2)
                .map(|o| o.0)
        } else {
            None
        };
        let Some(pid) = owner else {
            self.clear_pid();
            self.sweep_orphans().await;
            return;
        };
        self.log(&format!("adopted running llama-server pid {pid}"));
        let active = std::fs::read_to_string(self.logs.join("active_profile.json"));
        let active: Option<Active> = active.ok().and_then(|t| serde_json::from_str(&t).ok());
        {
            let mut l = self.live();
            if let Some(a) = active.filter(|a| a.pid == pid) {
                l.cmd = a.cmd.clone();
                l.engine = a.engine.clone();
                l.exe = a.cmd.first().cloned().unwrap_or_default();
                l.active = Some(a);
            }
            l.foreign = ours != Some(pid);
        }
        self.adopt(pid);
    }

    /// Model processes whose router died while no dashboard was looking still hold the card.
    async fn sweep_orphans(&self) {
        let known = self
            .db
            .run(|s| s.get("children"))
            .await
            .ok()
            .flatten()
            .unwrap_or_default();
        let known: Vec<u32> = serde_json::from_str(&known).unwrap_or_default();
        if known.is_empty() {
            return;
        }
        let watched: Vec<u16> = self.cfg.watched().iter().map(|w| w.port).collect();
        let killed = self
            .os(move |s| {
                let (procs, listeners) = (s.processes(), s.listeners());
                let keep: Vec<u32> = watched
                    .iter()
                    .filter_map(|p| listeners.get(p).copied())
                    .collect();
                let orphan = |pid: &u32| {
                    procs.get(pid).is_some_and(|p| {
                        let parent_lives =
                            procs.get(&p.parent).is_some_and(|q| s.is_llama(&q.name));
                        s.is_llama(&p.name) && !parent_lives && !keep.contains(pid)
                    })
                };
                let left: Vec<u32> = known.into_iter().filter(orphan).collect();
                left.iter().for_each(|p| s.kill(*p, false));
                left
            })
            .await
            .unwrap_or_default();
        if !killed.is_empty() {
            self.log(&format!(
                "ended model processes left by a server that died: {killed:?}"
            ));
        }
        self.store(|s| s.set("children", None));
    }

    /// A plain start uses models.ini as it is.
    pub(crate) fn plain_start(&self) -> StartSpec {
        StartSpec {
            engine: crate::config::DEFAULT_ENGINE.into(),
            exe: PathBuf::from(&self.cfg.server_exe),
            preset: self.ini_path(),
            models_max: self.cfg.models_max,
        }
    }

    pub(crate) async fn start_server(&self, spec: StartSpec) -> Act<Started> {
        let port = self.cfg.router_port;
        if self.router_alive(Duration::from_millis(1500)).await
            && let Some((pid, _, true)) = self.owner(port).await
        {
            self.adopt(pid);
            return Ok(Started { pid, already: true });
        }
        if util::port_open(&self.cfg.host, port, Duration::from_millis(300)).await {
            let (name, pid) = match self.owner(port).await {
                Some((pid, name, _)) => (name, format!("pid {pid}")),
                None => ("another program".into(), "pid not known".into()),
            };
            return Err(format!(
                "Port {port} is already in use by {name} ({pid}). Close it or change router_port in config.json."
            )
            .into());
        }
        if !spec.exe.is_file() {
            return Err(format!(
                "llama-server not found at {}. Correct server_exe or engines in config.json.",
                spec.exe.display()
            )
            .into());
        }
        self.ensure_models_ini()
            .map_err(|e| format!("Could not write models.ini: {e}"))?;
        self.step("Starting llama-server");
        let mut cmd: Vec<String> = ["--host", &self.cfg.host, "--port"]
            .map(String::from)
            .to_vec();
        cmd.extend([
            port.to_string(),
            "--models-preset".into(),
            spec.preset.display().to_string(),
        ]);
        cmd.extend([
            "--models-max".into(),
            spec.models_max.to_string(),
            "--metrics".into(),
        ]);
        cmd.extend(self.cfg.extra_args());

        self.set_active(None);
        self.begin_log().await.map_err(|e| {
            format!(
                "Could not write {}: {e}. Check the disk and the folder's rights.",
                self.server_log().display()
            )
        })?;
        let this_start = {
            let mut l = self.live();
            l.server_gone(Phase::Starting, "");
            l.engine = spec.engine.clone();
            l.exe = spec.exe.display().to_string();
            l.foreign = false;
            l.last_tps.clear();
            l.starts += 1;
            l.starts
        };
        let (exe, args, log) = (spec.exe.clone(), cmd.clone(), self.server_log());
        // The pid is recorded inside the blocking call: an action cut short here must not lose a process it started.
        let app = self.arc();
        let spawned = self
            .os(move |s| {
                let cwd = exe.parent().map(PathBuf::from).unwrap_or_default();
                let r = s.spawn(&dash_platform::Spawn {
                    exe: &exe,
                    args: &args,
                    cwd: &cwd,
                    log: &log,
                });
                if let Ok(pid) = &r {
                    let mut l = app.live();
                    // Stop may have come while the program was being started.
                    if l.phase == Phase::Starting && l.starts == this_start {
                        l.pid = Some(*pid);
                        l.started_at = Some(util::now());
                        drop(l);
                        app.write_pid(*pid);
                    } else {
                        drop(l);
                        s.kill(*pid, true);
                    }
                }
                r
            })
            .await;
        let pid = match spawned {
            Some(Ok(pid)) => pid,
            other => {
                let why = other
                    .and_then(Result::err)
                    .map_or("no answer".to_string(), |e| format!("{e:#}"));
                self.live().server_gone(Phase::Stopped, "");
                return Err(format!(
                    "Could not start llama-server: {why}. Check server_exe in config.json."
                )
                .into());
            }
        };
        cmd.insert(0, spec.exe.display().to_string());
        self.live().cmd = cmd;
        self.log(&format!("started llama-server pid {pid}"));
        self.publish();
        let begun = Instant::now();
        while begun.elapsed() < START_LIMIT {
            if let Some(code) = self.os(move |s| s.exit_code(pid)).await.flatten() {
                return Err(
                    self.start_failed(format!("llama-server exited during startup (code {code})."))
                );
            }
            if self.router_alive(Duration::from_secs(1)).await {
                let mut l = self.live();
                l.phase = Phase::Running;
                l.responsive = true;
                return Ok(Started {
                    pid,
                    already: false,
                });
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        self.os(move |s| s.kill(pid, true)).await;
        Err(self
            .start_failed("llama-server did not answer within 45 seconds and was stopped.".into()))
    }

    fn start_failed(&self, msg: String) -> Fail {
        self.live().server_gone(Phase::Crashed, msg.clone());
        self.clear_pid();
        self.log(&msg);
        Fail {
            error: msg,
            log: self.log_end(),
            cancelled: false,
        }
    }

    /// Ends the server and its models. True when there was nothing to stop.
    pub(crate) async fn stop_server(&self, limit: Duration) -> Act<bool> {
        let port = self.cfg.router_port;
        let begun = Instant::now();
        let known = self.live().pid;
        let mut pid = match known {
            Some(p) => self
                .os(move |s| s.processes().get(&p).is_some_and(|x| s.is_llama(&x.name)))
                .await
                .filter(|x| *x)
                .and(known),
            None => None,
        };
        if pid.is_none() && self.router_alive(Duration::from_millis(800)).await {
            pid = self.owner(port).await.filter(|o| o.2).map(|o| o.0);
        }
        let Some(pid) = pid else {
            self.forget_server();
            return Ok(true);
        };
        self.step("Stopping llama-server");
        let mut kids = {
            let mut l = self.live();
            l.phase = Phase::Stopping;
            l.children.clone()
        };
        kids.extend(self.os(move |s| children(s, pid)).await.unwrap_or_default());
        kids.sort_unstable();
        kids.dedup();
        self.os(move |s| s.kill(pid, true)).await;
        let mut all = vec![pid];
        all.extend(&kids);
        loop {
            let ids = all.clone();
            let left = self
                .os(move |s| {
                    let procs = s.processes();
                    ids.into_iter()
                        .filter(|p| procs.get(p).is_some_and(|x| s.is_llama(&x.name)))
                        .collect::<Vec<_>>()
                })
                .await
                .unwrap_or_default();
            if left.is_empty()
                && !util::port_open(&self.cfg.host, port, Duration::from_millis(100)).await
            {
                break;
            }
            if begun.elapsed() > limit {
                let msg = "Stop did not complete yet: a llama-server process is still closing. Wait, then press Stop again if it stays.";
                let mut l = self.live();
                l.children = left;
                l.message = msg.into();
                return Err(msg.into());
            }
            self.os(move |s| left.iter().for_each(|p| s.kill(*p, false)))
                .await;
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        self.log(&format!(
            "stopped llama-server pid {pid} (children {kids:?})"
        ));
        self.forget_server();
        Ok(false)
    }

    pub(crate) fn forget_server(&self) {
        self.set_active(None);
        self.live().server_gone(Phase::Stopped, "");
        self.clear_pid();
        self.store(|s| s.set("children", None));
    }

    pub(crate) fn require_running(&self) -> Act {
        if self.live().phase == Phase::Running {
            return Ok(());
        }
        Err("The server is not running. Start it first.".into())
    }

    /// Asks the router to load a model. True when it was loaded or loading before.
    pub(crate) async fn load_model(&self, model: &str) -> Act<bool> {
        self.require_running()?;
        if ["loaded", "loading"].contains(&self.status_now(model).await.as_str()) {
            return Ok(true);
        }
        self.live().died_loading.remove(model);
        match self.router.load(model).await {
            Ok(()) => {
                self.live().unloading.remove(model);
                Ok(false)
            }
            Err(e) => Err(self.router_said(model, e)),
        }
    }

    /// True when it was not loaded before.
    pub(crate) async fn unload_model(&self, model: &str) -> Act<bool> {
        self.require_running()?;
        if self.status_now(model).await == "unloaded" {
            return Ok(true);
        }
        match self.router.unload(model).await {
            Ok(()) => {
                self.live()
                    .unloading
                    .insert(model.into(), util::now() + 30.0);
                Ok(false)
            }
            Err(e) => Err(self.router_said(model, e)),
        }
    }

    /// What the router says of a model at this moment. Empty when it does not know it.
    async fn status_now(&self, model: &str) -> String {
        let all = tokio::time::timeout(Duration::from_secs(3), self.router.models()).await;
        let all = all.ok().and_then(Result::ok).unwrap_or_default();
        all.into_iter()
            .find(|m| m.id == model)
            .map(|m| m.status)
            .unwrap_or_default()
    }

    fn router_said(&self, model: &str, e: HttpError) -> Fail {
        match e.code {
            0 => "llama-server did not answer. Try again, or stop and start the server.".into(),
            404 => format!("Model '{model}' is not in models.ini.").into(),
            c if e.text.is_empty() => format!("llama-server answered {c}.").into(),
            _ => e.text.into(),
        }
    }

    /// Loads one model and waits until it can be used.
    pub(crate) async fn load_and_wait(&self, id: &str, limit: Duration) -> Act {
        self.step(format!("Loading {id}"));
        self.load_model(id).await.map_err(|f| Fail {
            error: format!("{id}: {}", f.error),
            ..f
        })?;
        let begun = Instant::now();
        let mut closed_since: Option<Instant> = None;
        loop {
            let found =
                match tokio::time::timeout(Duration::from_secs(3), self.router.models()).await {
                    Ok(Ok(all)) => all.into_iter().find(|m| m.id == id),
                    _ => None,
                };
            let died = self.live().died_loading.contains(id);
            let (status, failed) = found
                .as_ref()
                .map_or(("", false), |m| (m.status.as_str(), m.failed));
            if status == "loaded" {
                return Ok(());
            }
            if failed || died {
                let how = match found.as_ref().and_then(|m| m.exit_code) {
                    Some(code) => format!("failed to load (exit code {code})"),
                    None => "stopped while loading".to_string(),
                };
                return Err(self.with_log(format!(
                    "{id} {how}. It may not fit in memory: try a smaller context."
                )));
            }
            if status == "loading" {
                // b9524 can say `loading` for ever after the process has died; its port tells the truth.
                let open = match found.as_ref().and_then(|m| m.port) {
                    Some(p) => util::port_open(&self.cfg.host, p, Duration::from_millis(200)).await,
                    None => false,
                };
                let since = *closed_since.get_or_insert_with(Instant::now);
                if open {
                    closed_since = None;
                } else if since.elapsed() > Duration::from_secs(4) {
                    let _ =
                        tokio::time::timeout(Duration::from_secs(5), self.router.unload(id)).await;
                    return Err(self.with_log(format!(
                        "{id} stopped while loading. It may not fit in memory: try a smaller context."
                    )));
                }
            } else if begun.elapsed() > Duration::from_secs(5) {
                if self.live().phase != Phase::Running {
                    return Err(self.with_log(format!("The server stopped while loading {id}.")));
                }
                if status == "unloaded" && begun.elapsed() > Duration::from_secs(10) {
                    return Err(self.with_log(format!(
                        "{id} was unloaded again right after loading started."
                    )));
                }
            }
            if self.live().phase == Phase::Crashed {
                return Err(self.with_log(format!("The server stopped while loading {id}.")));
            }
            if begun.elapsed() > limit {
                return Err(self.with_log(format!(
                    "{id} did not finish loading within {} seconds. Raise load_timeout_s if it only needs longer.",
                    limit.as_secs()
                )));
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    pub(crate) fn with_log(&self, error: String) -> Fail {
        Fail {
            error,
            log: self.log_end(),
            cancelled: false,
        }
    }
}

pub const NOT_OUR_LOG: &str = "This llama-server was started by another program, so its log cannot be read. Calls come from its counters and calls close together may be merged. Stop and start the server here for exact calls.";

/// llama-server processes below `pid`.
pub fn children(s: &dyn dash_platform::Platform, pid: u32) -> Vec<u32> {
    let procs = s.processes();
    let mut found: Vec<u32> = vec![];
    let mut look = vec![pid];
    while let Some(p) = look.pop() {
        for q in procs
            .values()
            .filter(|q| q.parent == p && q.pid != pid && s.is_llama(&q.name))
        {
            if !found.contains(&q.pid) {
                found.push(q.pid);
                look.push(q.pid);
            }
        }
    }
    found
}
