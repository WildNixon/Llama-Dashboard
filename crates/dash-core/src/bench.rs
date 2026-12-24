//! Runs a speed test: the profile as it is, then each change alone, then the original setup back.
//! `dash_data::bench` says what to test and what the numbers mean.
use crate::{
    app::{Act, App, Fail, No, lock},
    keep::keep,
    leases::Confirm,
    live::Active,
    projects::Target,
    server::{CHANGE_LIMIT, StartSpec},
    setup::Plan,
    util,
};
use dash_data::bench as rules;
use dash_types::*;
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use std::{
    panic::AssertUnwindSafe,
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;

pub(crate) const TWICE: &str = "A speed test is already running. Cancel it first.";
const NOTE: &str = "bench_restore";
const COUNT: &str = "bench_count";
const LAST: &str = "bench_last";
const ONE_GENERATION: Duration = Duration::from_secs(300);

pub struct BenchAsk {
    pub project: String,
    pub profile: String,
    pub model: String,
    pub tests: Option<Vec<BenchChange>>,
    pub prompt: Option<String>,
    pub n_predict: u32,
    pub repeats: u32,
    pub confirm: Confirm,
}

struct How {
    prompts: Vec<String>,
    n_predict: u32,
    repeats: u32,
}

/// How the server was before the test, kept in the store in case the dashboard is killed in the middle.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Before {
    running: bool,
    pid: Option<u32>,
    engine: String,
    exe: PathBuf,
    preset: PathBuf,
    nmax: u32,
    active: Option<Active>,
    loaded: Vec<String>,
    /// The test's own server, once it has started.
    test_pid: Option<u32>,
}

struct Measured {
    result: BenchResult,
    /// The output for each prompt.
    texts: Vec<String>,
}

/// What is changed, and the model with it, or why it cannot be measured.
type Variant = (Option<BenchChange>, Result<ProfileModel, String>);

fn describe(c: Option<&BenchChange>) -> String {
    c.map_or("the profile as it is".into(), |c| {
        format!("{} = {}", c.setting, c.value)
    })
}

impl App {
    pub async fn bench_start(&self, a: BenchAsk) -> Result<Bench, No> {
        let t = self.projects.resolve(&a.profile, Some(&a.project))?;
        self.plan(&t)?;
        let Some(base) = t.profile.models.iter().find(|m| m.id == a.model).cloned() else {
            let ids: Vec<&str> = t.profile.models.iter().map(|m| m.id.as_str()).collect();
            return Err(format!(
                "Profile '{}' has no model {}. It has: {}.",
                a.profile,
                a.model,
                ids.join(", ")
            )
            .into());
        };
        let tests = match a.tests {
            Some(t) if !t.is_empty() => t.into_iter().map(|c| (c, None)).collect(),
            _ => rules::default_tests(&self.as_started(&base, &t)),
        };
        let mut variants: Vec<Variant> = vec![(None, Ok(base.clone()))];
        for (c, why_not) in tests {
            let m = match why_not {
                Some(e) => Err(e),
                None => Ok(rules::apply(&base, &c).map_err(|e| format!("{e:#}"))?),
            };
            variants.push((Some(c), m));
        }
        self.blocked(&t).await?;
        if self.live().benching() {
            return Err(TWICE.into());
        }
        let count = self.db.run(|s| {
            let n = s
                .get(COUNT)?
                .and_then(|t| t.parse::<i64>().ok())
                .unwrap_or(0)
                + 1;
            s.set(COUNT, Some(&n.to_string()))?;
            Ok(n)
        });
        let bench = Bench {
            id: count.await.map_err(|e| format!("{e:#}"))?,
            status: BenchStatus::Running,
            project: t.project.clone(),
            profile: t.profile.name.clone(),
            model: base.id.clone(),
            step: "Waiting to start".into(),
            total: variants.len() as u32,
            ..Bench::default()
        };
        let cancel = CancellationToken::new();
        self.take_for_bench(&a.confirm, bench.clone(), cancel.clone())?;
        self.publish();
        let prompts = a.prompt.map_or_else(rules::prompts, |p| vec![p]);
        let how = How {
            prompts,
            n_predict: a.n_predict.clamp(1, 4096),
            repeats: a.repeats.clamp(1, 20),
        };
        let app = self.arc();
        tokio::spawn(async move {
            let work = app.clone();
            let of = t.clone();
            let test = async move { work.bench(&of, variants, &how, cancel).await };
            let r = app.act(CancellationToken::new(), test).await;
            app.bench_over(r, |change| keep(&t, &rules::apply(&base, change).ok()?));
        });
        Ok(bench)
    }

    /// The model with what the profile leaves open filled in from where the server takes it.
    fn as_started(&self, m: &ProfileModel, t: &Target) -> ProfileModel {
        let mut m = m.clone();
        let ini = self.ini().ok();
        let own = ini
            .as_ref()
            .and_then(|i| i.models().into_iter().find(|k| k.id == m.id));
        if m.ctx.is_none() {
            let own = own.map(|k| k.settings).unwrap_or_default();
            let all = ini.map(|i| i.defaults()).unwrap_or_default();
            m.ctx = own.ctx.or(all.ctx);
            m.slots = m.slots.or(own.slots).or(all.slots);
        }
        for (k, v) in &t.profile.flags {
            m.flags.entry(k.clone()).or_insert_with(|| v.clone());
        }
        m
    }

    pub fn bench_last(&self) -> Option<Bench> {
        self.live().bench.clone()
    }

    /// The original setup is put back before the test is over.
    pub fn bench_cancel(&self) -> Result<(), No> {
        if !self.live().benching() {
            return Err("No speed test is running.".into());
        }
        lock(&self.bench_token).cancel();
        self.bench_step("Cancelling, and putting the original setup back");
        Ok(())
    }

    fn bench_step(&self, text: &str) {
        if let Some(b) = &mut self.live().bench {
            b.step = text.into();
        }
        self.publish();
    }

    /// `keep` says how to write a change into the project's file.
    fn bench_over(
        &self,
        r: Act<Option<String>>,
        keep: impl Fn(&BenchChange) -> Option<(String, String)>,
    ) {
        let last = {
            let mut l = self.live();
            let Some(b) = &mut l.bench else { return };
            b.step.clear();
            match r {
                Ok(None) => {
                    let (advice, recommended) = rules::decide(&b.results);
                    (b.keep, b.keep_where) = recommended.as_ref().and_then(&keep).unzip();
                    (b.status, b.advice, b.recommended) = (BenchStatus::Done, advice, recommended);
                }
                Ok(Some(e)) => (b.status, b.error) = (BenchStatus::Failed, Some(e)),
                // Its own cancel, or Stop.
                Err(f) if f.cancelled => {
                    (b.status, b.error) = (
                        BenchStatus::Cancelled,
                        (!f.error.is_empty()).then_some(f.error),
                    );
                }
                Err(f) => (b.status, b.error) = (BenchStatus::Failed, Some(f.error)),
            }
            b.clone()
        };
        // After Stop there is no setup to put back: the user wanted the server off.
        self.store(|s| s.set(NOTE, None));
        if let Ok(text) = serde_json::to_string(&last) {
            self.store(move |s| s.set(LAST, Some(&text)));
        }
        self.publish();
        self.pass_on();
    }

    /// Ok(None) when every variant was measured, Ok(Some) when the test itself failed. The setup is back either way.
    async fn bench(
        &self,
        t: &Target,
        variants: Vec<Variant>,
        how: &How,
        cancel: CancellationToken,
    ) -> Act<Option<String>> {
        let mut before = self.before();
        let failed = tokio::select! {
            biased;
            () = cancel.cancelled() => None,
            r = AssertUnwindSafe(self.measure_all(t, variants, how, &mut before)).catch_unwind() => Some(match r {
                Ok(r) => r.err().map(|f| f.error),
                // A fault of ours is no reason to leave the test's server running.
                Err(_) => Some("The speed test broke off because of a fault in the dashboard. logs/launcher.log may say more.".into()),
            }),
        };
        self.bench_step("Putting the original setup back");
        if let Err(f) = self.put_back(&before).await {
            return Err(format!(
                "The original setup could not be put back: {} Press Set up again.",
                f.error
            )
            .into());
        }
        failed.ok_or(Fail {
            cancelled: true,
            ..Fail::default()
        })
    }

    fn before(&self) -> Before {
        let l = self.live();
        let active = l.active().cloned();
        let preset_at = l
            .cmd
            .iter()
            .position(|a| a == "--models-preset")
            .and_then(|i| l.cmd.get(i + 1));
        Before {
            running: l.phase == Phase::Running,
            pid: l.pid,
            engine: l.engine.clone(),
            exe: if l.exe.is_empty() {
                PathBuf::from(&self.cfg.server_exe)
            } else {
                PathBuf::from(&l.exe)
            },
            preset: preset_at
                .map(PathBuf::from)
                .unwrap_or_else(|| self.ini_path()),
            nmax: active.as_ref().map_or(self.cfg.models_max, |a| a.nmax),
            loaded: l
                .models
                .iter()
                .filter(|m| m.status == "loaded")
                .map(|m| m.id.clone())
                .collect(),
            active,
            test_pid: None,
        }
    }

    async fn note(&self, b: &Before) -> Act {
        let text = serde_json::to_string(b).map_err(|e| e.to_string())?;
        let saved = self.db.run(move |s| s.set(NOTE, Some(&text))).await;
        saved.map_err(|e| {
            format!("The test cannot go on, because the setup could not be noted: {e:#}").into()
        })
    }

    async fn measure_all(
        &self,
        t: &Target,
        variants: Vec<Variant>,
        how: &How,
        before: &mut Before,
    ) -> Act {
        let mut first: Option<Vec<String>> = None;
        for (i, (change, model)) in variants.into_iter().enumerate() {
            self.bench_step(&format!("Testing {}", describe(change.as_ref())));
            let done = match model {
                Ok(m) => self.measure(t, &m, change.clone(), how, before).await,
                Err(why) => Err(why.into()),
            };
            let result = match (done, &first) {
                (Ok(m), None) => {
                    first = Some(m.texts);
                    m.result
                }
                (Ok(m), Some(base)) => BenchResult {
                    same_output: Some(m.texts == *base),
                    ..m.result
                },
                // Without the baseline there is nothing to compare with. Its result says why.
                (Err(f), None) => {
                    if let Some(b) = &mut self.live().bench {
                        b.results.push(BenchResult {
                            error: Some(f.error.clone()),
                            ..BenchResult::default()
                        });
                    }
                    return Err(f);
                }
                (Err(f), Some(_)) => BenchResult {
                    change,
                    error: Some(f.error),
                    ..BenchResult::default()
                },
            };
            if let Some(b) = &mut self.live().bench {
                b.results.push(result);
                b.done = i as u32 + 1;
            }
            self.publish();
        }
        Ok(())
    }

    async fn measure(
        &self,
        t: &Target,
        model: &ProfileModel,
        change: Option<BenchChange>,
        how: &How,
        before: &mut Before,
    ) -> Act<Measured> {
        let mut t = t.clone();
        for m in t.profile.models.iter_mut().filter(|m| m.id == model.id) {
            *m = model.clone();
        }
        let plan = self.plan(&t)?;
        self.start_for_test(&plan, before).await?;
        for m in &t.profile.models {
            self.load_and_wait(&m.id, Duration::from_secs(t.profile.load_timeout_s.max(1)))
                .await?;
        }
        let what = describe(change.as_ref());
        let slots = model.slots.unwrap_or(1).max(1);
        let (mut tps, mut ttft, mut total, mut texts) = (vec![], vec![], vec![], vec![]);
        for prompt in &how.prompts {
            for n in 0..=how.repeats {
                self.step(format!("Measuring {what}, {n} of {}", how.repeats));
                let begun = Instant::now();
                // As many at once as there are slots: that is what more slots are for.
                let one = || {
                    self.router
                        .generate(&model.id, prompt, how.n_predict, 0, true)
                };
                let runs = futures_util::future::try_join_all((0..slots).map(|_| one()));
                let answers = match tokio::time::timeout(ONE_GENERATION, runs).await {
                    Ok(Ok(a)) => a,
                    Ok(Err(e)) => {
                        return Err(
                            format!("The generation failed ({}): {}", e.code, e.text).into()
                        );
                    }
                    Err(_) => {
                        return Err(
                            "A generation took longer than 5 minutes. Use a smaller n_predict."
                                .into(),
                        );
                    }
                };
                let wall = begun.elapsed().as_secs_f64();
                if n == 0 {
                    // Warm-up: too slow to count, but its text is the same as any other.
                    texts.push(answers[0].text.clone());
                    continue;
                }
                let out: u64 = answers.iter().map(|g| g.out_tokens).sum();
                total.push(out as f64 / wall.max(1e-6));
                for g in answers.iter().filter(|g| g.gen_ms > 0.0) {
                    tps.push(g.out_tokens as f64 / (g.gen_ms / 1000.0));
                    ttft.push(g.prompt_ms);
                }
            }
        }
        let mut result = rules::summarise(change, &tps, &ttft);
        total.sort_by(f64::total_cmp);
        result.total_tps = total.get(total.len() / 2).map(|v| util::round(*v, 1));
        let held = self.model_memory(&model.id).await;
        (result.vram_mib, result.spill_mib) = (held.map(|h| h.0), held.map(|h| h.1));
        Ok(Measured { result, texts })
    }

    async fn start_for_test(&self, plan: &Plan, before: &mut Before) -> Act {
        before.test_pid = None;
        self.note(before).await?;
        self.stop_server(CHANGE_LIMIT).await?;
        let preset = self.logs.join("speed-test.ini");
        util::write_whole(&preset, &plan.text)
            .map_err(|e| format!("{} could not be written: {e}", preset.display()))?;
        let spec = StartSpec {
            engine: plan.engine.clone(),
            exe: plan.exe.clone(),
            preset,
            models_max: plan.nmax,
        };
        before.test_pid = Some(self.start_server(spec).await?.pid);
        self.note(before).await
    }

    async fn put_back(&self, b: &Before) -> Act {
        // Cancelled before anything changed. A server that is being stopped keeps its pid until it is gone.
        let untouched = {
            let l = self.live();
            l.phase == Phase::Running && l.pid == b.pid
        };
        if b.running && b.pid.is_some() && untouched {
            return Ok(());
        }
        self.stop_server(CHANGE_LIMIT).await?;
        if !b.running {
            return Ok(());
        }
        let spec = StartSpec {
            engine: b.engine.clone(),
            exe: b.exe.clone(),
            preset: b.preset.clone(),
            models_max: b.nmax,
        };
        let pid = self.start_server(spec).await?.pid;
        if let Some(a) = &b.active {
            let cmd = self.live().cmd.clone();
            self.set_active(Some(Active {
                pid,
                cmd,
                ..a.clone()
            }));
        }
        for id in &b.loaded {
            self.load_and_wait(id, Duration::from_secs(300)).await?;
        }
        Ok(())
    }

    /// At launch: a test that was cut off by the end of the dashboard left its own server running, so put the user's
    /// back. A server that is not the test's is left alone, and none is ever started where none runs.
    pub(crate) async fn restore_after_bench(&self) {
        let read = self.db.run(|s| Ok((s.get(NOTE)?, s.get(LAST)?))).await;
        let Ok((note, last)) = read else { return };
        self.live().bench = last.and_then(|t| serde_json::from_str(&t).ok());
        let Some(b) = note.and_then(|t| serde_json::from_str::<Before>(&t).ok()) else {
            return;
        };
        let is_tests = {
            let l = self.live();
            match (l.pid, b.test_pid) {
                (None, _) => false,
                (Some(p), Some(test)) => p == test,
                // Killed between starting the test's server and noting its pid.
                (Some(p), None) => Some(p) != b.pid && !l.foreign,
            }
        };
        if !is_tests {
            if b.running && self.live().pid.is_none() {
                let what = b
                    .active
                    .map_or("the server".into(), |a| format!("profile {}", a.name));
                self.live().notice("bench", format!(
                    "A speed test was cut off and the server is off. To go on as before, start {what} again."
                ));
            }
            self.store(|s| s.set(NOTE, None));
            return;
        }
        self.log("a speed test was cut off; putting the original setup back");
        let app = self.arc();
        tokio::spawn(async move {
            let work = app.clone();
            let r = app
                .act(
                    CancellationToken::new(),
                    async move { work.put_back(&b).await },
                )
                .await;
            if let Err(f) = r {
                let text = format!(
                    "A speed test was cut off, and the setup before it could not be put back: {} Press Set up.",
                    f.error
                );
                app.log(&text);
                app.live().notice("bench", text);
            }
            app.store(|s| s.set(NOTE, None));
        });
    }
}
