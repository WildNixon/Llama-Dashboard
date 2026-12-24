//! Everything known right now, and how it becomes the `State` the page sees.
use crate::{config::Config, projects::Loaded, recent::Recent, util};
use dash_engine::client::Metrics;
use dash_platform::ProcId;
use dash_types::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::PathBuf,
};

/// Finished calls kept at hand; the store has the rest.
pub const CALLS_KEPT: usize = 200;

/// The profile set up on the running server, kept in `logs/active_profile.json` as launcher.py does.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Active {
    pub name: String,
    pub project: String,
    pub engine: String,
    /// Names the exact preset, model limit and engine, to see whether the server can be used again as it is.
    pub sig: String,
    pub pid: u32,
    pub preset: PathBuf,
    pub cmd: Vec<String>,
    pub nmax: u32,
}

/// The last readings of one model's slots and counters.
#[derive(Debug, Clone, Default)]
pub struct Reading {
    pub stats: Stats,
    pub activity: Activity,
    /// When readings began to fail, by `util::steady`.
    pub failing_since: Option<f64>,
    /// When a figure of the slots last changed, by `util::steady`. A busy slot that stands still is stuck.
    pub moved: f64,
    pub port: Option<u16>,
    /// By slot and task: when, how many tokens, and the speed worked out then.
    pub decoded: HashMap<(i64, Option<i64>), (f64, u64, f64)>,
    pub counters: Option<Metrics>,
}

/// When a run had the card, to give each call its run.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub run: i64,
    pub project: String,
    pub profile: String,
    pub from: f64,
    pub to: Option<f64>,
}

#[derive(Default)]
pub struct Live {
    pub ready: bool,
    pub read_at: f64,

    pub phase: Phase,
    pub pid: Option<u32>,
    /// When that process started, by the system. With the pid it names one process for good.
    pub pid_started: Option<u64>,
    pub started_at: Option<f64>,
    pub message: String,
    pub children: Vec<ProcId>,
    /// When they were last listed, by `util::steady`.
    pub children_at: f64,
    pub responsive: bool,
    pub engine: String,
    pub exe: String,
    pub build: Option<String>,
    pub step: String,
    pub restarts: u32,
    pub cmd: Vec<String>,
    pub active: Option<Active>,
    /// The project and the name of the profile being set up.
    pub applying: Option<(String, String)>,
    pub last_check: Option<Readiness>,
    pub tests: BTreeMap<String, TestGen>,
    /// Unload accepted, not finished: model to the time after which we stop saying so.
    pub unloading: HashMap<String, f64>,
    /// Models whose load died without the router noticing.
    pub died_loading: HashSet<String>,
    pub closed_since: HashMap<(String, u16), f64>,

    pub models: Vec<Model>,
    /// Command line of each model, as the router gives it.
    pub args: HashMap<String, Vec<String>>,
    pub readings: HashMap<String, Reading>,
    /// By the same keys.
    pub recent: HashMap<String, Recent>,
    pub defaults: ModelSettings,
    pub gpus: Option<Vec<Gpu>>,
    pub gpus_at: f64,
    pub memory: HashMap<u32, (f64, f64)>,
    pub listeners: HashMap<u16, u32>,
    pub watched: Vec<Watched>,
    pub log: Vec<String>,
    /// Size and time of the log when `log` was read.
    pub log_mark: Option<(u64, Option<std::time::SystemTime>)>,

    pub calls: VecDeque<Call>,
    /// Speed of each model's last finished call.
    pub last_tps: HashMap<String, f64>,
    /// Prompt progress from the log, for builds that write it there.
    pub progress: HashMap<(String, i64), f64>,
    /// Why calls cannot be read from the log, when they cannot.
    pub log_problem: Option<String>,
    /// Adopted from another program, so its log is not ours to read.
    pub foreign: bool,
    /// Counts starts, so a process that arrives late is not taken for the current one.
    pub starts: u64,
    pub windows: Vec<Window>,

    pub run: Option<Run>,
    pub findings: Vec<Finding>,
    pub bench: Option<Bench>,
    /// (key, text): one of each key at most.
    pub notices: Vec<(String, String)>,
    pub recovering: bool,
}

impl Live {
    /// The active profile, while the server it was set up on still runs.
    pub fn active(&self) -> Option<&Active> {
        self.active.as_ref().filter(|a| self.pid == Some(a.pid))
    }

    /// The server's process.
    pub fn server(&self) -> Option<ProcId> {
        Some(ProcId {
            pid: self.pid?,
            started: self.pid_started,
        })
    }

    pub fn set_server(&mut self, id: ProcId) {
        self.pid = Some(id.pid);
        self.pid_started = id.started;
    }

    pub fn benching(&self) -> bool {
        self.bench
            .as_ref()
            .is_some_and(|b| b.status == BenchStatus::Running)
    }

    pub fn notice(&mut self, key: &str, text: impl Into<String>) {
        self.notices.retain(|(k, _)| k != key);
        self.notices.push((key.into(), text.into()));
        if self.notices.len() > 20 {
            self.notices.remove(0);
        }
    }

    pub fn clear_notice(&mut self, key: &str) {
        self.notices.retain(|(k, _)| k != key);
    }

    pub fn model(&self, id: &str) -> Option<&Model> {
        self.models.iter().find(|m| m.id == id)
    }

    /// The process that serves a model.
    pub fn model_pid(&self, m: &Model) -> Option<u32> {
        self.listeners.get(&m.port?).copied()
    }

    /// Nothing is running any more: forget what only made sense while it was.
    pub fn server_gone(&mut self, phase: Phase, message: impl Into<String>) {
        self.phase = phase;
        self.message = message.into();
        self.pid = None;
        self.pid_started = None;
        self.started_at = None;
        self.build = None;
        self.responsive = false;
        self.children.clear();
        self.children_at = 0.0;
        self.unloading.clear();
        self.closed_since.clear();
        self.died_loading.clear();
        self.readings.retain(|k, _| k.starts_with(WATCH_KEY));
        self.recent.retain(|k, _| k.starts_with(WATCH_KEY));
        self.args.clear();
        self.tests.clear();
        self.progress.clear();
        for m in &mut self.models {
            m.status = "unloaded".into();
            (m.port, m.exit_code) = (None, None);
        }
    }

    pub fn add_call(&mut self, c: Call) {
        if self.calls.iter().any(|x| x.id == c.id) {
            return;
        }
        if let Some(t) = c.gen_tps.filter(|_| c.out_tokens > 1) {
            self.last_tps.insert(c.model.clone(), t);
        }
        let ours = self.started_at.is_some_and(|t| c.ts >= t);
        if let Some(n) = c.draft_tokens.filter(|_| ours) {
            let sum = &mut self.recent.entry(c.model.clone()).or_default().drafted;
            sum.0 += n;
            sum.1 += c.draft_accepted.unwrap_or(0);
        }
        self.calls.push_back(c.with_cached());
        while self.calls.len() > CALLS_KEPT {
            self.calls.pop_front();
        }
    }

    /// The run that had the card at a moment.
    pub fn window_at(&self, ts: f64) -> Option<&Window> {
        self.windows
            .iter()
            .rev()
            .find(|w| w.from <= ts && w.to.is_none_or(|t| ts <= t))
    }

    /// Whether some call has moved in the last `silence` seconds, as far as the readings tell. `now` is by
    /// `util::steady`.
    pub fn call_in_progress(&self, now: f64, silence: f64) -> bool {
        self.models
            .iter()
            .filter(|m| m.status == "loaded")
            .filter_map(|m| self.readings.get(&m.id))
            .filter_map(|r| match r.failing_since {
                _ if r.stats.busy > 0 => Some(r.moved),
                // It may have taken a call since it last answered.
                since => since.map(|t| t.max(r.moved)),
            })
            .any(|t| now - t < silence)
    }

    /// The log says how far a prompt has been read, also while the model does not answer about its slots.
    pub fn prompt_read(&mut self, model: String, task: i64, progress: f64) {
        if self.progress.len() > 1000 {
            self.progress.clear();
        }
        let old = self.progress.insert((model.clone(), task), progress);
        if old != Some(progress)
            && let Some(r) = self.readings.get_mut(&model)
        {
            r.moved = util::steady();
        }
    }

    /// A model's figures, with what only the last minutes and the calls can tell.
    pub fn stats(&self, key: &str, now: f64) -> Option<Stats> {
        let r = self.readings.get(key)?;
        let mut s = r.stats.clone();
        if let Some(recent) = self.recent.get(key) {
            s.waits = recent.waits(now);
            if r.counters.as_ref().is_none_or(|c| c.drafted.is_none()) {
                (s.drafted, s.draft_accepted) = recent.drafted;
            }
        }
        Some(s)
    }

    fn model_state(&self, m: &Model, bandwidth: Option<f64>, now: f64) -> Model {
        let mut m = m.clone();
        let last = self.last_tps.get(&m.id).copied();
        if m.status != "loaded" {
            return m;
        }
        if let (Some(r), Some(mut s)) = (self.readings.get(&m.id), self.stats(&m.id, now)) {
            // Before the first call is known, the counters' own average is the best there is.
            s.tps_avg = last.unwrap_or(s.tps_avg);
            for slot in s
                .slots
                .iter_mut()
                .filter(|s| s.activity == Activity::Reading)
            {
                let logged = slot
                    .task
                    .and_then(|t| self.progress.get(&(m.id.clone(), t)));
                slot.prompt_progress = slot.prompt_progress.or(logged.copied());
            }
            m.activity = Some(r.activity);
            m.stats = Some(s);
        }
        m.pid = self.model_pid(&m);
        if let Some((own, shared)) = m.pid.and_then(|p| self.memory.get(&p)) {
            m.vram_dedicated_mib = Some(own.round());
            m.vram_shared_mib = Some(shared.round());
        }
        m.speed = last
            .filter(|t| *t > 0.0)
            .and_then(|t| dash_data::findings::speed_limit(bandwidth, &m.path, m.size, t));
        m
    }

    pub fn state(&self, cfg: &Config, projects: &[Loaded], lease: LeaseState, now: f64) -> State {
        let gpu = self.gpus.clone().map(|mut g| {
            if let (Some(b), Some(first)) = (cfg.bandwidth_gbs, g.first_mut()) {
                first.bandwidth_gbs = Some(b);
            }
            g
        });
        let bandwidth = gpu
            .as_ref()
            .and_then(|g| g.first())
            .and_then(|g| g.bandwidth_gbs)
            .or(cfg.bandwidth_gbs);
        let mut models: Vec<Model> = self
            .models
            .iter()
            .map(|m| self.model_state(m, bandwidth, now))
            .collect();
        models.sort_by_key(|m| m.id.to_lowercase());
        let running = self.phase == Phase::Running;
        let names = projects.iter().flat_map(|l| {
            l.project.profiles.iter().map(|p| ProfileName {
                name: p.name.clone(),
                description: p.description.clone(),
                models: p.models.iter().map(|m| m.id.clone()).collect(),
                project: l.project.id.clone(),
            })
        });
        State {
            ok: true,
            ready: self.ready,
            time: self.read_at,
            version: env!("CARGO_PKG_VERSION").into(),
            server: Server {
                phase: self.phase,
                pid: self.pid,
                port: cfg.router_port,
                responsive: running.then_some(self.responsive),
                uptime: self
                    .started_at
                    .filter(|_| running)
                    .map(|t| (now - t).max(0.0) as i64),
                message: self.message.clone(),
                models_max: self
                    .active()
                    .map(|a| a.nmax)
                    .filter(|n| *n > 0)
                    .unwrap_or(cfg.models_max),
                exe: if self.exe.is_empty() {
                    cfg.server_exe.clone()
                } else {
                    self.exe.clone()
                },
                url: cfg.router_url(),
                children: self.children.len(),
                engine: if self.engine.is_empty() {
                    "default".into()
                } else {
                    self.engine.clone()
                },
                build: self.build.clone(),
                step: self.step.clone(),
                restarts: self.restarts,
            },
            models,
            gpu,
            watched: self.watched.clone(),
            log: self.log.clone(),
            profile: ProfileState {
                names: names.collect(),
                active: self.active().map(|a| a.name.clone()),
                active_project: self.active().map(|a| a.project.clone()),
                applying: self.applying.as_ref().map(|a| a.1.clone()),
                applying_project: self.applying.as_ref().map(|a| a.0.clone()),
                check: self.last_check.clone(),
            },
            calls: self
                .calls
                .iter()
                .skip(self.calls.len().saturating_sub(15))
                .cloned()
                .collect(),
            defaults: self.defaults.clone(),
            projects: projects.iter().map(|l| l.project.clone()).collect(),
            lease,
            run: self.run.clone(),
            findings: self.findings.clone(),
            bench: self.bench.clone(),
            calls_exact: self.log_problem.is_none(),
            notices: self
                .notices
                .iter()
                .map(|(_, t)| t.clone())
                .chain(self.log_problem.clone())
                .collect(),
            events: vec![],
        }
    }
}

/// Readings of watched ports are kept under this and the port number.
pub const WATCH_KEY: &str = "\0watch";

impl Reading {
    /// Takes in a good reading of the slots. Returns true when a generation was seen for the first time, so its speed
    /// is not known yet.
    pub fn slots(&mut self, raw: &[dash_engine::client::RawSlot], at: f64) -> bool {
        let mut fresh = false;
        let mut kept = HashMap::new();
        let mut out = vec![];
        for s in raw {
            let activity = match (s.busy, s.decoded) {
                (false, _) => Activity::Idle,
                (true, 0) => Activity::Reading,
                (true, _) => Activity::Generating,
            };
            let key = (s.id, s.task);
            let mut tps = 0.0;
            if activity == Activity::Generating {
                match self.decoded.get(&key) {
                    // Too close together to divide by; the last figure is better.
                    Some(&(t, n, was)) if at - t < 0.25 && was > 0.0 => {
                        tps = was;
                        kept.insert(key, (t, n, was));
                    }
                    Some(&(t, n, _)) if at > t && s.decoded >= n => {
                        tps = (s.decoded - n) as f64 / (at - t);
                        kept.insert(key, (at, s.decoded, tps));
                    }
                    _ => {
                        fresh = true;
                        kept.insert(key, (at, s.decoded, 0.0));
                    }
                }
            }
            let phase = match activity {
                Activity::Reading => SlotPhase::Reading,
                Activity::Generating => SlotPhase::Writing,
                _ => SlotPhase::Idle,
            };
            let done = (s.prompt_processed + s.prompt_cached).min(s.prompt_total);
            let reading = activity == Activity::Reading;
            out.push(Slot {
                id: s.id,
                busy: s.busy,
                task: s.task,
                n_ctx: s.n_ctx,
                ctx_used: s.ctx_used,
                decoded: if s.busy { s.decoded } else { 0 },
                remaining: s.remaining.filter(|_| s.busy),
                tps: util::round(tps, 1),
                activity,
                prompt_total: s.prompt_total,
                prompt_done: done,
                prompt_progress: (reading && s.prompt_total > 0)
                    .then_some(done as f64 / s.prompt_total as f64),
                phase,
                cached: s.prompt_cached.min(s.ctx_used),
                params: s.params.clone(),
            });
        }
        let figures = |all: &[Slot]| -> Vec<_> {
            let one = |s: &Slot| (s.id, s.task, s.busy, s.decoded, s.prompt_done, s.ctx_used);
            all.iter().map(one).collect()
        };
        if figures(&out) != figures(&self.stats.slots) {
            self.moved = util::steady();
        }
        self.decoded = kept;
        self.failing_since = None;
        self.activity = [Activity::Generating, Activity::Reading]
            .into_iter()
            .find(|a| out.iter().any(|s| s.activity == *a))
            .unwrap_or_default();
        let st = &mut self.stats;
        st.tps_live = util::round(out.iter().map(|s| s.tps).sum(), 1);
        st.busy = out.iter().filter(|s| s.busy).count() as u32;
        st.slots = out;
        st.slots_ok = true;
        st.read_at = at;
        fresh
    }

    /// The last values stay; only the answer to "is it answering" changes.
    pub fn failed(&mut self, at: f64) {
        self.activity = Activity::NotAnswering;
        self.stats.slots_ok = false;
        self.failing_since.get_or_insert(at);
    }

    pub fn metrics(&mut self, m: Metrics) {
        let per = |n: f64, s: f64| if s > 0.0 { util::round(n / s, 1) } else { 0.0 };
        let st = &mut self.stats;
        st.prompt_tps_avg = per(m.prompt_tokens, m.prompt_seconds);
        // Replaced by the last call's speed for models whose calls we record.
        st.tps_avg = per(m.out_tokens, m.out_seconds);
        st.tokens_out = m.out_tokens as u64;
        st.tokens_in = m.prompt_tokens as u64;
        st.deferred = m.deferred;
        st.ctx_peak = m.most_held as u64;
        st.busy_per_decode = util::round(m.busy_per_decode, 2);
        st.drafted = m.drafted.unwrap_or(0.0) as u64;
        st.draft_accepted = m.draft_accepted.unwrap_or(0.0) as u64;
        self.counters = Some(m);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dash_engine::client::RawSlot;

    fn slot(busy: bool, decoded: u64) -> RawSlot {
        RawSlot {
            busy,
            decoded,
            task: Some(1),
            n_ctx: 100,
            prompt_total: 50,
            prompt_processed: 10,
            prompt_cached: 15,
            ..RawSlot::default()
        }
    }

    #[test]
    fn a_prompt_being_read_is_not_generating_and_does_not_slow_the_first_speed() {
        let mut r = Reading::default();
        assert!(!r.slots(&[slot(true, 0)], 0.0));
        assert_eq!(
            (r.activity, r.stats.slots[0].prompt_progress),
            (Activity::Reading, Some(0.5))
        );
        // The first output after 9 s of reading says nothing about speed yet.
        assert!(r.slots(&[slot(true, 30)], 9.0));
        assert!(!r.slots(&[slot(true, 45)], 9.3));
        assert_eq!((r.activity, r.stats.tps_live), (Activity::Generating, 50.0));
        // Two readings close together keep the last figure instead of showing 0.
        r.slots(&[slot(true, 45)], 9.35);
        assert_eq!(r.stats.tps_live, 50.0);
        r.slots(&[slot(false, 0)], 11.0);
        assert_eq!(
            (r.activity, r.stats.busy, r.stats.tps_live),
            (Activity::Idle, 0, 0.0)
        );
    }

    #[test]
    fn a_failed_reading_keeps_the_last_values() {
        let mut r = Reading::default();
        r.slots(&[slot(true, 0)], 1.0);
        r.failed(2.5);
        r.failed(4.0);
        assert_eq!(
            (r.activity, r.stats.busy, r.stats.read_at),
            (Activity::NotAnswering, 1, 1.0)
        );
        assert!(!r.stats.slots_ok);
        assert_eq!(r.failing_since, Some(2.5));
    }

    #[test]
    fn calls_find_their_run_by_time() {
        let w = |run, from, to| Window {
            run,
            project: "p".into(),
            profile: "q".into(),
            from,
            to,
        };
        let l = Live {
            windows: vec![w(1, 10.0, Some(20.0)), w(2, 21.0, None)],
            ..Live::default()
        };
        let run = |ts| l.window_at(ts).map(|w| w.run);
        assert_eq!(
            [run(5.0), run(20.0), run(20.5), run(99.0)],
            [None, Some(1), None, Some(2)]
        );
    }
}
