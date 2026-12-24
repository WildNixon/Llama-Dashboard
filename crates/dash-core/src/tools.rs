//! Fit estimates, the probe, findings, and clearing out what is old.
use crate::{
    app::{App, No},
    projects::Target,
    util,
};
use dash_data::store::CallFilter;
use dash_engine::fit;
use dash_types::*;
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration};

/// llama-server's own limit for each model's prompt cache, in MiB.
const CACHE_RAM_DEFAULT: i64 = 8192;
const FINDINGS_S: f64 = 900.0;

pub enum FitAsk {
    Profile(String),
    Model(ProfileModel),
}

impl App {
    /// For the page. A request that still waits for its turn gives way to a newer one about the same model or profile.
    pub async fn fit(&self, ask: FitAsk) -> Result<Fit, No> {
        let what = match &ask {
            FitAsk::Profile(name) => format!("profile {name}"),
            FitAsk::Model(m) => format!("model {}", m.id),
        };
        let t = match ask {
            FitAsk::Profile(name) => self.projects.resolve(&name, None)?,
            FitAsk::Model(m) => Target {
                profile: Profile {
                    models: vec![m],
                    ..Profile::default()
                },
                ..Target::default()
            },
        };
        let known = self.ini()?.models();
        if let Some(m) = t
            .profile
            .models
            .iter()
            .find(|m| !known.iter().any(|k| k.id == m.id))
        {
            return Err(format!("Model '{}' is not in models.ini.", m.id).into());
        }
        let number = self.estimates.ask(&what);
        self.estimate_while(&t, || self.estimates.is_newest(&what, number))
            .await
            .ok_or_else(|| "A newer estimate was asked for, so this one was left out.".into())
    }

    /// The estimate for a profile's models together. Never fails: what cannot be worked out is `unknown`.
    pub(crate) async fn estimate(&self, t: &Target) -> Fit {
        self.estimate_while(t, || true).await.unwrap_or_default()
    }

    /// None when `wanted` said no before the end.
    async fn estimate_while(&self, t: &Target, wanted: impl Fn() -> bool) -> Option<Fit> {
        let exe = match (&self.cfg.fit_exe, self.cfg.engine_exe(t.engine.as_deref())) {
            (Some(p), _) => PathBuf::from(p),
            (None, Ok((_, server))) => fit::beside(&server),
            (None, Err(e)) => {
                return Some(Fit {
                    error: Some(e),
                    verdict: "unknown".into(),
                    ..Fit::default()
                });
            }
        };
        let known = self.ini().map(|i| i.models()).unwrap_or_default();
        let mut models = vec![];
        for m in &t.profile.models {
            let Some(k) = known.iter().find(|k| k.id == m.id) else {
                let error = Some("not in models.ini".into());
                models.push(FitModel {
                    id: m.id.clone(),
                    error,
                    ..FitModel::default()
                });
                continue;
            };
            // What the profile leaves open comes from models.ini, as it does when the server starts.
            let mut m = m.clone();
            if m.ctx.is_none() {
                m.ctx = k.settings.ctx;
                m.slots = m.slots.or(k.settings.slots);
            }
            for (key, v) in &t.profile.flags {
                m.flags.entry(key.clone()).or_insert_with(|| v.clone());
            }
            let path = std::path::Path::new(&k.path);
            let layers = self.cfg.default_gpu_layers;
            let mut row = self.estimates.row(&exe, path, &m, layers, &wanted).await?;
            if row.error.is_none() {
                // The estimate leaves out the part that reads images, which goes on the card too.
                let images = k.mmproj.as_ref().and_then(|p| std::fs::metadata(p).ok());
                let mib = images.map_or(0.0, |f| f.len() as f64 / 1_048_576.0);
                row.model_mib += mib;
                row.total_mib += mib;
            }
            models.push(row);
        }
        let (card, other) = self.card_and_others();
        Some(fit::judge(models, card, other, self.cfg.fit_margin_mib))
    }

    /// Size of the card, and what programs other than our models use of it.
    fn card_and_others(&self) -> (Option<f64>, Option<f64>) {
        let l = self.live();
        let Some(card) = l.gpus.as_ref().and_then(|g| g.first()) else {
            return (None, None);
        };
        let loaded = l.models.iter().filter(|m| m.status == "loaded");
        let ours: Option<f64> = loaded
            .map(|m| l.memory.get(&l.model_pid(m)?).map(|x| x.0))
            .sum();
        // Without knowing what our own models hold, the rest cannot be told either.
        let other = card
            .used_mib
            .zip(ours)
            .map(|(used, ours)| (used - ours).max(0.0));
        (card.total_mib, other)
    }

    pub async fn probe(
        &self,
        model: &str,
        prompt: &str,
        n_predict: u32,
        top: u32,
    ) -> Result<Probe, No> {
        self.require_running()?;
        if self
            .live()
            .model(model)
            .is_none_or(|m| m.status != "loaded")
        {
            return Err(format!(
                "{model} is not loaded. Load it first; a probe never loads a model."
            )
            .into());
        }
        let run = self.router.generate(model, prompt, n_predict, top, false);
        let g = match tokio::time::timeout(Duration::from_secs(300), run).await {
            Ok(Ok(g)) => g,
            Ok(Err(e)) if e.code == 0 => {
                return Err("llama-server did not answer. Try again.".into());
            }
            Ok(Err(e)) => {
                return Err(format!("llama-server answered {}: {}", e.code, e.text).into());
            }
            Err(_) => {
                return Err("The probe took longer than 5 minutes. Ask for fewer tokens.".into());
            }
        };
        Ok(dash_data::probe::probe(model, &g.probs, top))
    }

    pub async fn reuse(&self, project: Option<String>, days: f64) -> Result<Value, No> {
        let rows = self
            .db
            .run(move |s| s.reuse(project.as_deref(), days))
            .await
            .map_err(|e| format!("{e:#}"))?;
        let models: Vec<Value> = rows
            .iter()
            .map(|m| {
                let all = m.prompt_tokens + m.reused_tokens;
                let pct = if all > 0 { util::round(100.0 * m.reused_tokens as f64 / all as f64, 1) } else { 0.0 };
                json!({"model": m.model, "calls": m.calls, "prompt_tokens": m.prompt_tokens,
                    "reused_tokens": m.reused_tokens, "reuse_pct": pct, "advice": dash_data::findings::reuse_advice(m)})
            })
            .collect();
        Ok(json!({"ok": true, "models": models}))
    }

    /// Works out the findings from the last 15 minutes and the state now.
    pub(crate) async fn diagnose(&self) {
        let state = self.state();
        let models: Vec<String> = state.models.iter().map(|m| m.id.clone()).collect();
        let since = util::now() - FINDINGS_S;
        let read = self.db.run(move |s| {
            let calls = s.calls(&CallFilter {
                n: 5000,
                since: Some(since),
                ..CallFilter::default()
            })?;
            let mut medians = vec![];
            for m in models {
                if calls.iter().any(|c| c.model == m)
                    && let Some(v) = s.median_tps(&m)?
                {
                    medians.push((m, v));
                }
            }
            Ok((calls, medians))
        });
        let Ok((calls, medians)) = read.await else {
            return;
        };
        let system_memory_mib = self.os(|s| s.system_memory_mib()).await.flatten();
        let cache: Vec<(String, i64)> = {
            let l = self.live();
            let loaded = l.models.iter().filter(|m| m.status == "loaded");
            loaded
                .map(|m| {
                    (
                        m.id.clone(),
                        cache_ram(l.args.get(&m.id).map_or(&[][..], Vec::as_slice)),
                    )
                })
                .collect()
        };
        let findings = dash_data::findings::findings(&dash_data::findings::Facts {
            state: Some(&state),
            calls: &calls,
            medians: &medians,
            system_memory_mib,
            cache_ram_mib: &cache,
        });
        self.live().findings = findings;
        self.check_groups();
    }

    /// A project blocked by a group that config does not have is not protected by it, so say so.
    fn check_groups(&self) {
        let known: Vec<String> = self.cfg.watched().into_iter().map(|w| w.group).collect();
        let projects = self.projects.recent();
        let mut live = self.live();
        live.notices.retain(|(k, _)| !k.starts_with("group:"));
        for l in projects.iter() {
            for g in l
                .project
                .blocked_by
                .iter()
                .filter(|g| *g != crate::projects::ANY_WATCHED && !known.contains(g))
            {
                let id = &l.project.id;
                let text = format!(
                    "Project {id} is blocked by '{g}', which is not in config.json's watch_groups, so nothing blocks it. \
                     Add the group or correct the name."
                );
                live.notice(&format!("group:{id}"), text);
            }
        }
    }

    /// Deletes calls, samples and run records that are older than config allows.
    pub(crate) async fn clean_up(&self) {
        let days = self.cfg.keep_days;
        if !days.is_finite() || days <= 0.0 {
            return;
        }
        let now = util::now();
        let before = match self
            .db
            .run(move |s| s.delete_old(now, days * 86400.0))
            .await
        {
            Ok(t) => t,
            Err(e) => return self.store_failed(&format!("{e:#}")),
        };
        let dir = self.logs.join("runs");
        let removed = tokio::task::spawn_blocking(move || {
            let mut n = 0;
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let ours = f
                    .path()
                    .extension()
                    .is_some_and(|e| e == "json" || e == "html");
                let age = f.metadata().and_then(|m| m.modified()).ok();
                let ts = age
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs_f64());
                if ours && ts.is_some_and(|t| t < before) && std::fs::remove_file(f.path()).is_ok()
                {
                    n += 1;
                }
            }
            n
        });
        if let Ok(n @ 1..) = removed.await {
            self.log(&format!("deleted {n} run records older than {days} days"));
        }
    }
}

fn cache_ram(args: &[String]) -> i64 {
    let at = args
        .iter()
        .rposition(|a| a == "--cache-ram" || a == "-cram");
    at.and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(CACHE_RAM_DEFAULT)
}

#[cfg(test)]
mod tests {
    #[test]
    fn cache_ram_from_the_command_line() {
        let args = |s: &str| s.split(' ').map(str::to_string).collect::<Vec<_>>();
        assert_eq!(super::cache_ram(&args("x --cache-ram 2048 --port 1")), 2048);
        assert_eq!(super::cache_ram(&args("x --port 1")), 8192);
        assert_eq!(super::cache_ram(&args("x --cache-ram -1")), -1);
    }
}
