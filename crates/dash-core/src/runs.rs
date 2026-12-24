//! Runs: opened with a lease, closed with it, with events in between and a report at the end.
use crate::{
    app::{App, No},
    live::Window,
    projects::Target,
    util,
};
use dash_data::store::HistoryQuery;
use dash_types::*;
use std::{collections::BTreeMap, sync::atomic::Ordering::SeqCst};

/// Card memory in shared system memory above this is a spill.
const SPILL_MIB: f64 = 300.0;

/// What identifies a run's settings when two are compared.
fn settings(t: &Target) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let p = &t.profile;
    p.flags
        .iter()
        .for_each(|(k, v)| _ = out.insert(k.clone(), v.clone()));
    if let Some(n) = p.models_max {
        out.insert("models_max".into(), n.to_string());
    }
    for (i, m) in p.models.iter().enumerate() {
        let who = if m.role.is_empty() {
            format!("model {}", i + 1)
        } else {
            m.role.clone()
        };
        out.insert(format!("{who}.model"), m.id.clone());
        out.insert(
            format!("{who}.ctx"),
            m.ctx.map_or("default".into(), |n| n.to_string()),
        );
        out.insert(
            format!("{who}.slots"),
            m.slots.map_or("auto".into(), |n| n.to_string()),
        );
        m.flags
            .iter()
            .for_each(|(k, v)| _ = out.insert(format!("{who}.{k}"), v.clone()));
    }
    out
}

impl App {
    /// Opens the run of a lease that was just given the card.
    pub(crate) async fn open_run(&self, lease: &Lease, name: &str, t: &Target) {
        let started = util::now();
        let run = Run {
            project: t.project.clone(),
            profile: t.profile.name.clone(),
            name: name.into(),
            started,
            engine: t
                .engine
                .clone()
                .unwrap_or_else(|| crate::config::DEFAULT_ENGINE.into()),
            settings: settings(t),
            ..Run::default()
        };
        let row = run.clone();
        let id = match self.db.run(move |s| s.start_run(&row)).await {
            Ok(id) => id,
            Err(e) => return self.store_failed(&format!("{e:#}")),
        };
        {
            let mut l = self.live();
            l.windows.push(Window {
                run: id,
                project: run.project.clone(),
                profile: run.profile.clone(),
                from: started,
                to: None,
            });
            l.restarts = 0;
            l.run = Some(Run { id, ..run });
            for key in ["watched", "spill", "restart", "lease"] {
                l.clear_notice(key);
            }
        }
        let gone = {
            let mut book = self.book();
            book.set_run(&lease.id, id);
            book.holder()
                .is_none_or(|h| h.id != lease.id)
                .then(|| book.find(&lease.id))
                .flatten()
        };
        match gone {
            // It was released before the run was even written down.
            Some(l) => self.close_run(id, run_end(l.status), ""),
            None => self.save_leases(),
        }
    }

    /// Ends a run: at once for new calls, and in the background for the last ones, the summary and the report.
    pub(crate) fn close_run(&self, id: i64, status: RunStatus, why: &str) {
        let now = util::now();
        {
            let mut l = self.live();
            if let Some(w) = l.windows.iter_mut().find(|w| w.run == id && w.to.is_none()) {
                w.to = Some(now);
            }
        }
        if !why.is_empty() {
            let severity = if status == RunStatus::Finished {
                Severity::Info
            } else {
                Severity::Problem
            };
            self.run_event(id, severity, "end", why);
        }
        let app = self.arc();
        tokio::spawn(async move {
            app.log_pass().await;
            if let Err(e) = app.db.run(move |s| s.end_run(id, status, now)).await {
                return app.store_failed(&format!("{e:#}"));
            }
            if let Err(No::Fail(f)) = app.report(id).await.map(|html| app.keep_report(id, &html)) {
                app.log(&format!("report of run {id}: {}", f.error));
            }
            let mut l = app.live();
            if l.run.as_ref().is_some_and(|r| r.id == id) {
                l.run = None;
                l.restarts = 0;
            }
        });
    }

    fn keep_report(&self, id: i64, html: &str) {
        let dir = self.logs.join("runs");
        let done = std::fs::create_dir_all(&dir)
            .and_then(|()| util::write_whole(&dir.join(format!("run-{id}.html")), html));
        if let Err(e) = done {
            self.log(&format!("the report of run {id} could not be written: {e}"));
        }
    }

    pub(crate) fn run_event(&self, run: i64, severity: Severity, kind: &str, text: &str) {
        let e = RunEvent {
            ts: util::now(),
            severity,
            kind: kind.into(),
            text: text.into(),
        };
        self.log(&format!("run {run}: {text}"));
        self.store(move |s| s.add_event(run, &e));
    }

    /// Records something in the current run, and shows it.
    pub(crate) fn event(&self, severity: Severity, kind: &str, text: &str) {
        let run = self.book().holder().and_then(|h| h.run_id);
        if let Some(run) = run {
            self.run_event(run, severity, kind, text);
        }
        let when = util::stamp(util::now());
        self.live().notice(
            kind,
            format!("{} {text}", when.get(11..16).unwrap_or_default()),
        );
    }

    pub(crate) fn watched_started(&self, w: &Watched) {
        if self.book().holder().is_some() {
            let name = if w.name.is_empty() {
                String::new()
            } else {
                format!(" ({})", w.name)
            };
            self.event(
                Severity::Warning,
                "watched",
                &format!("A llama-server started on watched port {}{name} and now shares the card with this run.", w.port),
            );
        }
    }

    /// Once a second: a sample for the charts, spills, and the run shown on the page.
    pub(crate) async fn watch_the_run(&self, now: f64) {
        let state = self.state();
        let run = state.lease.holder.as_ref().and_then(|h| h.run_id);
        let loaded: Vec<&Model> = state
            .models
            .iter()
            .filter(|m| m.status == "loaded")
            .collect();
        if state.server.phase == Phase::Running {
            let card = state.gpu.as_ref().and_then(|g| g.first());
            let sample = dash_data::store::Sample {
                ts: now,
                run_id: run,
                gpu_util: card.and_then(|g| g.util),
                gpu_temp: card.and_then(|g| g.temp),
                vram_mib: card.and_then(|g| g.used_mib),
                models: loaded.iter().map(|m| sample(m)).collect(),
            };
            self.store(move |s| s.add_sample(&sample));
        }
        self.watch_spill();
        if let Some(id) = run
            && let Ok(Some(fresh)) = self.db.run(move |s| s.run(id)).await
        {
            let mut l = self.live();
            if l.run.as_ref().is_some_and(|r| r.id == id) {
                l.run = Some(fresh);
            }
        }
    }

    /// Says so once when a model does not fit on the card any more, with or without a run. Each model is judged by
    /// itself, because every program has a little shared memory.
    pub(crate) fn watch_spill(&self) {
        let (worst, known) = {
            let l = self.live();
            let loaded = l.models.iter().filter(|m| m.status == "loaded");
            let worst = loaded
                .filter_map(|m| Some((l.memory.get(&l.model_pid(m)?)?.1, m.id.clone())))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            (worst, l.notices.iter().any(|(k, _)| k == "spill"))
        };
        let spill = worst.as_ref().map_or(0.0, |w| w.0);
        if let Some((mib, model)) = worst.filter(|_| spill > SPILL_MIB && !known) {
            self.event(
                Severity::Warning,
                "spill",
                &format!("{mib:.0} MiB of {model} does not fit on the card and is in slower system memory."),
            );
        } else if known && spill < SPILL_MIB / 2.0 {
            self.live().clear_notice("spill");
        }
    }

    pub(crate) async fn keep_awake_if_needed(&self) {
        let want = self.book().holder().is_some();
        if self.awake.swap(want, SeqCst) != want {
            self.os(move |s| s.keep_awake(want)).await;
        }
    }

    /// At launch: which runs had the card when, so calls missed meanwhile find theirs. Runs left open stay open until the
    /// lease is looked at.
    pub(crate) async fn restore_runs(&self) {
        let runs = self.db.run(|s| s.runs(None, 100)).await.unwrap_or_default();
        let mut windows: Vec<Window> = runs
            .into_iter()
            .map(|r| Window {
                run: r.id,
                project: r.project,
                profile: r.profile,
                from: r.started,
                to: r.ended,
            })
            .collect();
        windows.sort_by(|a, b| a.from.total_cmp(&b.from));
        self.live().windows = windows;
    }

    /// Closes every run left open by a crash, except the one that goes on.
    pub(crate) async fn abandon_runs(&self, keep: Option<i64>) {
        for r in self.db.run(|s| s.open_runs()).await.unwrap_or_default() {
            if Some(r.id) == keep {
                let mut l = self.live();
                l.restarts = r.summary.restarts;
                l.run = Some(r);
            } else {
                self.close_run(
                    r.id,
                    RunStatus::Abandoned,
                    "The dashboard closed during this run.",
                );
            }
        }
    }

    pub async fn run_by_id(&self, id: i64) -> Result<Run, No> {
        let run = self
            .db
            .run(move |s| s.run(id))
            .await
            .map_err(|e| format!("{e:#}"))?;
        run.ok_or_else(|| No::NotFound(format!("There is no run {id}.")))
    }

    pub async fn report(&self, id: i64) -> Result<String, No> {
        let run = self.run_by_id(id).await?;
        let q = HistoryQuery {
            metric: "tps".into(),
            from: run.started,
            to: run.ended.unwrap_or_else(util::now),
            run: Some(id),
            points: 300,
            ..HistoryQuery::default()
        };
        let speed = self
            .db
            .run(move |s| s.history(&q))
            .await
            .map_err(|e| format!("{e:#}"))?;
        Ok(dash_data::report::html(&run, &speed))
    }
}

pub(crate) fn run_end(s: LeaseStatus) -> RunStatus {
    if s == LeaseStatus::Failed {
        RunStatus::Failed
    } else {
        RunStatus::Finished
    }
}

fn sample(m: &Model) -> dash_data::store::ModelSample {
    let stats = m.stats.as_ref();
    dash_data::store::ModelSample {
        model: m.id.clone(),
        // 0 says that it was not writing. Unknown is something else.
        tps: match m.activity {
            Some(Activity::Generating) => stats.map(|s| s.tps_live).filter(|v| *v > 0.0),
            Some(Activity::Idle | Activity::Reading) => Some(0.0),
            _ => None,
        },
        ctx_used: stats.and_then(|s| s.slots.iter().map(|x| x.ctx_used).max()),
        n_ctx: stats.and_then(|s| s.slots.first()).map(|x| x.n_ctx),
        spill_mib: m.vram_shared_mib,
        vram_mib: m.vram_dedicated_mib,
        limit_pct: m.speed.as_ref().map(|s| s.percent),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pause_is_not_an_unknown_speed() {
        let tps = |activity, tps_live| {
            let stats = Some(Stats {
                tps_live,
                ..Stats::default()
            });
            sample(&Model {
                activity,
                stats,
                ..Model::default()
            })
            .tps
        };
        assert_eq!(tps(Some(Activity::Generating), 31.5), Some(31.5));
        assert_eq!(tps(Some(Activity::Generating), 0.0), None);
        assert_eq!(tps(Some(Activity::Idle), 0.0), Some(0.0));
        assert_eq!(tps(Some(Activity::Reading), 0.0), Some(0.0));
        assert_eq!(tps(Some(Activity::NotAnswering), 31.5), None);
        assert_eq!(tps(None, 0.0), None);
    }
}
