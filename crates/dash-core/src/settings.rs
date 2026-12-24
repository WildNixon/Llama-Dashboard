//! Context and slots of a model, changed in models.ini and at once on a running server.
use crate::{
    app::{Act, App, No},
    leases::Confirm,
    live::Active,
    util,
};
use dash_engine::client::RouterModel;
use dash_types::Phase;
use serde_json::{Value, json};
use std::time::Duration;
use tokio_util::sync::CancellationToken;

pub struct SettingsAsk {
    pub model: String,
    pub ctx: u64,
    pub slots: Option<u32>,
    /// Load the models again that the change unloaded.
    pub reload: bool,
    pub confirm: Confirm,
}

impl App {
    pub async fn settings(&self, a: SettingsAsk) -> Result<Value, No> {
        if !(512..=262_144).contains(&a.ctx) {
            return Err("Context must be a whole number from 512 to 262144.".into());
        }
        if a.slots.is_some_and(|n| !(1..=16).contains(&n)) {
            return Err("Slots must be a whole number from 1 to 16, or auto.".into());
        }
        if self.live().benching() {
            return Err("A speed test is running. Cancel it first.".into());
        }
        self.settings_disturb(&a.model, &a.confirm, false)?;
        let app = self.arc();
        Ok(self
            .act(CancellationToken::new(), async move {
                Ok(match app.settings_disturb(&a.model, &a.confirm, true) {
                    Ok(()) => Ok(app.save_settings(a).await?),
                    Err(no) => Err(no),
                })
            })
            .await??)
    }

    async fn save_settings(&self, a: SettingsAsk) -> Act<Value> {
        let mut ini = self.ini()?;
        if a.model != "*" && !ini.models().iter().any(|m| m.id == a.model) {
            return Err(format!("Model '{}' is not in models.ini.", a.model).into());
        }
        let limit = Duration::from_secs(3);
        // Asked before anything changes: these are what the change may unload.
        let running = self.live().phase == Phase::Running;
        let before = if running {
            self.list(limit).await
        } else {
            vec![]
        };
        ini.set(&a.model, a.ctx, a.slots)
            .and_then(|()| ini.write(&self.ini_path()))
            .map_err(|e| format!("Could not write models.ini: {e:#}"))?;
        self.log(&format!(
            "settings {}: ctx {} per request, slots {}",
            a.model,
            a.ctx,
            a.slots.map_or("auto".into(), |n| n.to_string())
        ));
        let active = self.live().active().cloned();
        let note = match active {
            Some(act) => self.update_profile(&act, &a).map_err(|e| {
                format!("Saved to models.ini, but the profile could not be updated: {e}")
            })?,
            None => String::new(),
        };
        if !running {
            return Ok(json!({"ok": true, "applied": false, "note": note}));
        }
        self.step("Applying the new settings");
        if !matches!(
            tokio::time::timeout(Duration::from_secs(15), self.router.reload_preset()).await,
            Ok(Ok(()))
        ) {
            return Ok(json!({"ok": true, "applied": false,
                "note": "Saved. Restart the server to use the new settings."}));
        }
        let after = self.list(limit).await;
        let mut reloaded = vec![];
        let mut errors = vec![];
        for m in before
            .iter()
            .filter(|m| ["loaded", "loading"].contains(&m.status.as_str()))
        {
            let dropped = after.iter().any(|n| n.id == m.id && n.status == "unloaded");
            if !dropped || !a.reload {
                continue;
            }
            match self.load_and_wait(&m.id, Duration::from_secs(300)).await {
                Ok(()) => reloaded.push(m.id.clone()),
                Err(f) => errors.push(f.error),
            }
        }
        let mut out =
            json!({"ok": errors.is_empty(), "applied": true, "reloaded": reloaded, "note": note});
        if !errors.is_empty() {
            let errors = errors.join(" ");
            out["error"] = format!(
                "Saved, but reloading failed: {errors} Try a smaller context or fewer slots."
            )
            .into();
        }
        Ok(out)
    }

    async fn list(&self, limit: Duration) -> Vec<RouterModel> {
        tokio::time::timeout(limit, self.router.models())
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    /// Keeps the running profile in step with an edit: its own file, its preset, and its signature.
    fn update_profile(&self, act: &Active, a: &SettingsAsk) -> Result<String, String> {
        // The profile may have been deleted since; then only models.ini counts.
        let Ok(t) = self.projects.resolve(&act.name, Some(&act.project)) else {
            return Ok(String::new());
        };
        let note = if self.projects.save_settings(&t, &a.model, a.ctx, a.slots)? {
            format!("Also saved to profile '{}'.", act.name)
        } else {
            String::new()
        };
        let t = self.projects.resolve(&act.name, Some(&act.project))?;
        let text = self
            .ini()?
            .preset(&t.profile.models, &t.profile.flags)
            .map_err(|e| format!("{e:#}"))?;
        util::write_whole(&act.preset, &text).map_err(|e| e.to_string())?;
        let (_, exe) = self.cfg.engine_exe(Some(&act.engine))?;
        let check = self.live().last_check.clone();
        self.set_active(Some(Active {
            sig: self.sig(&text, act.nmax, &exe),
            ..act.clone()
        }));
        self.live().last_check = check;
        Ok(note)
    }

    pub async fn rescan(&self) -> Result<Value, No> {
        let app = self.arc();
        let r = self
            .act(
                CancellationToken::new(),
                async move { app.rescan_now().await },
            )
            .await?;
        Ok(r)
    }

    async fn rescan_now(&self) -> Act<Value> {
        self.ensure_models_ini()?;
        let mut ini = self.ini()?;
        let added = ini
            .rescan(std::path::Path::new(&self.cfg.models_dir))
            .map_err(|e| format!("{e:#}"))?;
        let mut note = "";
        if !added.is_empty() {
            ini.write(&self.ini_path())
                .map_err(|e| format!("Could not write models.ini: {e:#}"))?;
            if self.live().phase == Phase::Running {
                let limit = Duration::from_secs(5);
                let _ = tokio::time::timeout(limit, self.router.reload_preset()).await;
                let known = self.list(limit).await;
                if !added.iter().all(|a| known.iter().any(|m| m.id == *a)) {
                    note = "Restart the server to see the new models.";
                }
            }
        }
        Ok(json!({"ok": true, "added": added, "note": note}))
    }
}
