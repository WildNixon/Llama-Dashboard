//! Setting up a profile: preset, server, models, test generation, and the check that it is all as asked.
use crate::{
    app::{Act, App, Fail},
    live::Active,
    projects::Target,
    server::{CHANGE_LIMIT, StartSpec},
    util,
};
use dash_types::*;
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::PathBuf, time::Duration};

const TEST_PROMPT: &str = "Write one short paragraph about a lighthouse keeper and the sea.";
const TEST_TOKENS: u32 = 32;
const TEST_LIMIT: Duration = Duration::from_secs(120);

/// A profile checked against models.ini, with the preset it needs. Making one changes nothing.
pub(crate) struct Plan {
    pub target: Target,
    pub paths: BTreeMap<String, String>,
    pub text: String,
    pub nmax: u32,
    pub engine: String,
    pub exe: PathBuf,
    pub sig: String,
}

pub(crate) struct Done {
    pub check: Readiness,
    pub restarted: bool,
    pub record: Value,
}

impl App {
    pub(crate) fn plan(&self, t: &Target) -> Result<Plan, String> {
        let whose = |e: String| format!("Profile '{}': {e}", t.profile.name);
        let ini = self.ini()?;
        let known = ini.models();
        let mut paths = BTreeMap::new();
        for m in &t.profile.models {
            let Some(k) = known.iter().find(|k| k.id == m.id) else {
                return Err(whose(format!("model {} is not in models.ini", m.id)));
            };
            if !std::path::Path::new(&k.path).is_file() {
                return Err(whose(format!(
                    "the file for {} is missing: {}",
                    m.id, k.path
                )));
            }
            paths.insert(m.id.clone(), k.path.clone());
        }
        let text = ini
            .preset(&t.profile.models, &t.profile.flags)
            .map_err(|e| whose(format!("{e:#}")))?;
        let nmax = (t.profile.models.len() as u32).max(t.profile.models_max.unwrap_or(0));
        let (engine, exe) = self.cfg.engine_exe(t.engine.as_deref()).map_err(whose)?;
        let sig = self.sig(&text, nmax, &exe);
        Ok(Plan {
            target: t.clone(),
            paths,
            text,
            nmax,
            engine,
            exe,
            sig,
        })
    }

    pub(crate) fn sig(&self, text: &str, nmax: u32, exe: &std::path::Path) -> String {
        util::hash(
            format!(
                "{text}|{nmax}|{:?}|{}",
                self.cfg.extra_args(),
                exe.display()
            )
            .as_bytes(),
        )
    }

    /// Why the profile may not have the card now, if a watched server is up.
    pub(crate) async fn blocked(&self, t: &Target) -> Result<(), String> {
        let ports = self.blockers(&t.blocked_by).await;
        if ports.is_empty() {
            return Ok(());
        }
        let ports: Vec<String> = ports.iter().map(u16::to_string).collect();
        Err(format!(
            "A llama-server is running on watched port(s) {}. This profile needs the GPU to itself: stop it first.",
            ports.join(", ")
        ))
    }

    /// Runs inside the supervisor's queue. Uses the running server as it is when nothing about it would change.
    pub(crate) async fn set_up(&self, plan: &Plan) -> Act<Done> {
        let begun = util::now();
        let whose = (
            plan.target.project.clone(),
            plan.target.profile.name.clone(),
        );
        let ids: Vec<&str> = plan
            .target
            .profile
            .models
            .iter()
            .map(|m| m.id.as_str())
            .collect();
        self.live().applying = Some(whose);
        let r = self.set_up_inner(plan, &ids).await;
        self.live().applying = None;
        let (check, restarted) = r?;
        // Whoever hears that it is ready must also see the models as loaded.
        self.refresh().await;
        self.know_build().await;
        let record = self.run_record(plan, &check, restarted, util::now() - begun);
        Ok(Done {
            check,
            restarted,
            record,
        })
    }

    async fn set_up_inner(&self, plan: &Plan, ids: &[&str]) -> Act<(Readiness, bool)> {
        let t = &plan.target;
        let same = {
            let l = self.live();
            l.phase == Phase::Running && l.active().is_some_and(|a| a.sig == plan.sig)
        };
        let reuse = same && self.router_alive(Duration::from_millis(1500)).await;
        if reuse {
            let renamed = self
                .live()
                .active()
                .filter(|a| a.name != t.profile.name || a.project != t.project)
                .cloned();
            if let Some(a) = renamed {
                self.set_active(Some(Active {
                    name: t.profile.name.clone(),
                    project: t.project.clone(),
                    ..a
                }));
            }
            self.unload_others(ids).await?;
        } else {
            self.stop_server(CHANGE_LIMIT).await?;
            // Profiles of two projects may share a name, so the project is part of the file's.
            let file = match t.project.as_str() {
                crate::projects::DEFAULT_PROJECT => {
                    format!("profile-{}.ini", util::safe_name(&t.profile.name))
                }
                p => format!("profile-{p}-{}.ini", util::safe_name(&t.profile.name)),
            };
            let preset = self.logs.join(file);
            util::write_whole(&preset, &plan.text)
                .map_err(|e| format!("{} could not be written: {e}", preset.display()))?;
            let spec = StartSpec {
                engine: plan.engine.clone(),
                exe: plan.exe.clone(),
                preset: preset.clone(),
                models_max: plan.nmax,
            };
            let started = self.start_server(spec).await?;
            let cmd = self.live().cmd.clone();
            self.set_active(Some(Active {
                name: t.profile.name.clone(),
                project: t.project.clone(),
                engine: plan.engine.clone(),
                sig: plan.sig.clone(),
                pid: started.pid,
                preset,
                cmd,
                nmax: plan.nmax,
            }));
        }
        let limit = Duration::from_secs(t.profile.load_timeout_s.max(1));
        let mut at_load = BTreeMap::new();
        for id in ids {
            self.load_and_wait(id, limit).await?;
            if let Some((mib, _)) = self.model_memory(id).await {
                at_load.insert(id.to_string(), mib);
            }
        }
        for m in &t.profile.models {
            self.test(m).await;
        }
        let check = self.readiness_of(Ok(t.clone()), &at_load).await;
        Ok((check, !reuse))
    }

    async fn unload_others(&self, ids: &[&str]) -> Act {
        let up = |s: &str| s == "loaded" || s == "loading";
        let mut others: Vec<String> = match self.router.models().await {
            Ok(all) => all
                .into_iter()
                .filter(|m| up(&m.status) && !ids.contains(&m.id.as_str()))
                .map(|m| m.id)
                .collect(),
            Err(_) => {
                return Err(
                    "Could not read the model list. Try again, or stop and start the server."
                        .into(),
                );
            }
        };
        for id in &others {
            self.step(format!("Unloading {id}"));
            self.unload_model(id).await?;
        }
        let end = util::now() + 40.0;
        while !others.is_empty() && util::now() < end {
            if let Ok(all) = self.router.models().await {
                others.retain(|id| all.iter().any(|m| m.id == *id && m.status != "unloaded"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        if others.is_empty() {
            return Ok(());
        }
        Err(format!(
            "Could not unload: {}. Stop the server, then set up again.",
            others.join(", ")
        )
        .into())
    }

    /// MiB the model's process holds right now: on the card, and what did not fit there.
    pub(crate) async fn model_memory(&self, id: &str) -> Option<(f64, f64)> {
        let port = self
            .router
            .models()
            .await
            .ok()?
            .into_iter()
            .find(|m| m.id == id)?
            .port?;
        self.os(move |s| {
            let pid = *s.listeners()?.get(&port)?;
            s.gpu_memory().get(&pid).map(|m| (m.0.round(), m.1.round()))
        })
        .await
        .flatten()
    }

    /// One short generation, so "ready" means the model has really produced text.
    pub(crate) async fn test(&self, m: &ProfileModel) -> TestGen {
        self.step(format!("Testing {}", m.id));
        let run = self
            .router
            .generate(&m.id, TEST_PROMPT, TEST_TOKENS, 0, true);
        let answer = tokio::time::timeout(TEST_LIMIT, run).await;
        let mut t = TestGen {
            min_tps: m.min_tps,
            time: util::stamp_spaced(util::now()),
            ..TestGen::default()
        };
        match answer {
            Ok(Ok(g)) => {
                t.tokens = g.out_tokens;
                if g.gen_ms > 0.0 {
                    t.tps = util::round(g.out_tokens as f64 / (g.gen_ms / 1000.0), 1);
                }
                t.error = if g.out_tokens == 0 {
                    Some("gave no output in the test.".into())
                } else {
                    m.min_tps.filter(|min| t.tps < *min).map(|min| {
                        format!(
                            "gave {} tokens per second in the test, less than the {min} asked for.",
                            t.tps
                        )
                    })
                };
            }
            Ok(Err(e)) => {
                let code = if e.code == 0 {
                    "no answer".to_string()
                } else {
                    format!("answer {}", e.code)
                };
                t.error = Some(
                    format!("failed the test generation ({code}). {}", e.text)
                        .trim()
                        .to_string(),
                );
            }
            Err(_) => {
                t.error = Some(format!(
                    "gave no complete answer to the test within {} s.",
                    TEST_LIMIT.as_secs()
                ));
            }
        }
        t.ok = t.error.is_none();
        self.live().tests.insert(m.id.clone(), t.clone());
        t
    }

    /// Read-only check that a profile is loaded as asked. Changes nothing and generates nothing.
    pub async fn readiness(&self, name: Option<&str>) -> Readiness {
        let active = self
            .live()
            .active()
            .map(|a| (a.name.clone(), a.project.clone()));
        let target = match (name, active) {
            (Some(n), Some((active, project))) if n == active => {
                self.projects.resolve(n, Some(&project))
            }
            (Some(n), _) => self.projects.resolve(n, None),
            (None, Some((n, project))) => self.projects.resolve(&n, Some(&project)),
            (None, None) => {
                return Readiness {
                    problems: vec!["No profile is set up.".into()],
                    time: util::stamp_spaced(util::now()),
                    ..Readiness::default()
                };
            }
        };
        self.readiness_of(
            target.map_err(|e| (name.map(str::to_string), e)),
            &BTreeMap::new(),
        )
        .await
    }

    async fn readiness_of(
        &self,
        target: Result<Target, (Option<String>, String)>,
        at_load: &BTreeMap<String, f64>,
    ) -> Readiness {
        let mut r = Readiness {
            time: util::stamp_spaced(util::now()),
            ..Readiness::default()
        };
        let t = match target {
            Ok(t) => t,
            Err((name, e)) => {
                r.profile = name;
                r.problems.push(e);
                return r;
            }
        };
        r.profile = Some(t.profile.name.clone());
        r.project = Some(t.project.clone());
        let plan = match self.plan(&t) {
            Ok(p) => p,
            Err(e) => {
                r.problems.push(e);
                return r;
            }
        };
        let port = self.cfg.router_port;
        let looked = self
            .os(move |s| (s.listeners(), s.gpu_memory(), s.gpus()))
            .await;
        let (listeners, memory, gpus) = looked.unwrap_or_default();
        // When the system does not say now, what it said a second ago is the best there is.
        let listeners = listeners.unwrap_or_else(|| self.live().listeners.clone());
        let (phase, pid, active, tests) = {
            let l = self.live();
            (l.phase, l.pid, l.active().cloned(), l.tests.clone())
        };
        let pid_is_listener = pid.is_some() && listeners.get(&port).copied() == pid;
        r.server = Some(ReadyServer {
            url: self.cfg.router_url(),
            pid,
            phase,
            pid_is_listener,
        });
        if phase != Phase::Running || !self.router_alive(Duration::from_millis(1500)).await {
            r.problems.push("The server is not running.".into());
            return r;
        }
        if !pid_is_listener {
            r.problems
                .push("The recorded server pid does not own the server port.".into());
        }
        let name = &t.profile.name;
        if active
            .as_ref()
            .is_none_or(|a| a.name != *name || a.project != t.project)
        {
            // By its name alone it could seem to be the one set up.
            let other = active.as_ref().filter(|a| a.name == *name);
            r.problems.push(match other {
                Some(a) => format!(
                    "Profile '{name}' of project {} is not the one set up; that of project {} is. Press Set up.",
                    t.project, a.project
                ),
                None => format!("Profile '{name}' is not the one set up. Press Set up."),
            });
        }
        let limit = Duration::from_secs(3);
        let current = tokio::time::timeout(limit, self.router.models())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let listed = tokio::time::timeout(limit, self.router.v1_models())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        for w in &t.profile.models {
            let found = current.iter().find(|m| m.id == w.id);
            let path = plan.paths.get(&w.id).cloned().unwrap_or_default();
            let mut row = ReadyModel {
                id: w.id.clone(),
                role: w.role.clone(),
                size_bytes: std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0),
                path,
                status: found.map_or("unknown".into(), |m| m.status.clone()),
                ctx_asked: w.ctx,
                slots_asked: w.slots,
                listed_in_v1_models: listed.contains(&w.id),
                args: found.map(|m| m.args.clone()).unwrap_or_default(),
                test: tests.get(&w.id).cloned(),
                ..ReadyModel::default()
            };
            if row.status == "loaded" {
                self.check_loaded(w, &mut row, &mut r.problems, limit).await;
                row.pid = found
                    .and_then(|m| m.port)
                    .and_then(|p| listeners.get(&p).copied());
                if let Some((own, shared)) = row.pid.and_then(|p| memory.get(&p)) {
                    let (own, shared) = (own.round(), shared.round());
                    row.vram_dedicated_mib = Some(own);
                    row.vram_shared_mib = Some(shared);
                    row.vram_dedicated_at_load_mib = at_load.get(&w.id).copied();
                    if let Some(before) = row.vram_dedicated_at_load_mib.filter(|b| b - own > 300.0)
                    {
                        r.warnings.push(format!(
                            "{}: {} MiB was pushed off the card when the next model loaded. The card is over-full; calls \
                             can be slower when the models take turns.",
                            w.id,
                            before - own
                        ));
                    }
                    if shared > 300.0 {
                        r.warnings.push(format!(
                            "{} is using {shared} MiB of shared system memory: it did not fully fit on the card and will \
                             run slowly.",
                            w.id
                        ));
                    }
                }
            } else {
                r.problems
                    .push(format!("{} is not loaded ({}).", w.id, row.status));
            }
            r.models.push(row);
        }
        let extra: Vec<&str> = current
            .iter()
            .filter(|m| {
                ["loaded", "loading"].contains(&m.status.as_str())
                    && !plan.paths.contains_key(&m.id)
            })
            .map(|m| m.id.as_str())
            .collect();
        if !extra.is_empty() {
            r.warnings.push(format!(
                "Also loaded, not part of this profile: {}.",
                extra.join(", ")
            ));
        }
        let busy = self.blockers(&[crate::projects::ANY_WATCHED.into()]).await;
        if !busy.is_empty() {
            let ports: Vec<String> = busy.iter().map(u16::to_string).collect();
            r.warnings.push(format!(
                "Another llama-server is sharing the GPU on port(s) {}.",
                ports.join(", ")
            ));
        }
        if let Some(g) = gpus.and_then(|g| g.into_iter().next())
            && let (Some(total), Some(used)) = (g.total_mib, g.used_mib)
        {
            let free = total - used;
            if free < 300.0 {
                r.warnings
                    .push(format!("Only {free:.0} MiB of VRAM is free."));
            }
            r.gpu = Some(ReadyGpu {
                name: g.name,
                total_mib: total,
                used_mib: used,
                free_mib: free,
            });
        }
        r.ready = r.problems.is_empty();
        self.live().last_check = Some(r.clone());
        r
    }

    async fn check_loaded(
        &self,
        w: &ProfileModel,
        row: &mut ReadyModel,
        problems: &mut Vec<String>,
        limit: Duration,
    ) {
        if !row.listed_in_v1_models {
            problems.push(format!("{} is not listed by /v1/models.", w.id));
        }
        match self.router.slots(Some(&w.id), limit).await {
            Ok(slots) if !slots.is_empty() => {
                row.slots = Some(slots.len() as u32);
                row.ctx = Some(slots[0].n_ctx);
                if let Some(asked) = w.ctx.filter(|c| slots[0].n_ctx < *c) {
                    problems.push(format!(
                        "{} has context {}, less than the {asked} asked for.",
                        w.id, slots[0].n_ctx
                    ));
                }
                if let Some(asked) = w.slots.filter(|n| slots.len() != *n as usize) {
                    problems.push(format!(
                        "{} has {} slots, not the {asked} asked for.",
                        w.id,
                        slots.len()
                    ));
                }
            }
            _ => problems.push(format!("Could not read the slots of {}.", w.id)),
        }
        if let Some(e) = row.test.as_ref().and_then(|t| t.error.as_ref()) {
            problems.push(format!("{} {e}", w.id));
        }
    }

    /// The JSON record launcher.py wrote for each setup; projects read it.
    fn run_record(&self, plan: &Plan, check: &Readiness, restarted: bool, seconds: f64) -> Value {
        let now = util::now();
        let (build, cmd) = {
            let l = self.live();
            (l.build.clone(), l.cmd.clone())
        };
        let mut server = serde_json::to_value(&check.server).unwrap_or_default();
        if let Some(s) = server.as_object_mut() {
            s.insert("exe".into(), plan.exe.display().to_string().into());
            s.insert("engine".into(), plan.engine.clone().into());
            s.insert("build".into(), build.into());
            s.insert("command".into(), json!(cmd));
            s.insert("restarted".into(), restarted.into());
        }
        let name = &plan.target.profile.name;
        let file = self.logs.join("runs").join(format!(
            "{}-{}.json",
            util::stamp_file(now),
            util::safe_name(name)
        ));
        let rec = json!({
            "time": util::stamp(now), "profile": name, "project": plan.target.project,
            "description": plan.target.profile.description, "ready": check.ready,
            "problems": check.problems, "warnings": check.warnings, "server": server,
            "setup_seconds": util::round(seconds, 1), "models": check.models, "gpu": check.gpu,
            "file": file.display().to_string(),
        });
        let text = serde_json::to_string_pretty(&rec).unwrap_or_default();
        let done = std::fs::create_dir_all(self.logs.join("runs"))
            .and_then(|()| util::write_whole(&file, &text))
            .and_then(|()| util::write_whole(&self.logs.join("last_profile_apply.json"), &text));
        if let Err(e) = done {
            self.log(&format!("could not write run record: {e}"));
        }
        rec
    }
}

/// "Ready" or the reasons why not, as a failed action.
pub(crate) fn must_be_ready(d: &Done) -> Act {
    if d.check.ready {
        return Ok(());
    }
    Err(Fail::from(format!(
        "Profile loaded but is not ready: {}",
        d.check.problems.join(" ")
    )))
}
