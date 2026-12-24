//! Leases in action: granting, preparing, ending, and the page's actions that may disturb one.
use crate::{
    app::{Act, App, Fail, No, lock, settle},
    leases::{Ask, Grant, Released},
    projects::Target,
    runs::run_end,
    server::STOP_LIMIT,
    setup::must_be_ready,
    util,
};
use dash_types::*;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

const LEASES: &str = "leases";
const IMPLICIT_TTL_S: u64 = 600;
/// Time a holder gets to renew after the dashboard itself was away.
const GRACE_S: f64 = 60.0;

pub struct LeaseAsk {
    pub project: String,
    pub profile: String,
    pub ttl_s: u64,
    pub wait: bool,
    pub name: String,
}

impl App {
    pub(crate) fn save_leases(&self) {
        // Taken and sent under one lock, so an older copy never lands last.
        let book = self.book();
        if let Ok(text) = serde_json::to_string(&*book) {
            self.store(move |s| s.set(LEASES, Some(&text)));
        }
    }

    /// Makes a prepared lease active. Written down before anyone can see it: a dashboard killed right after would
    /// otherwise prepare the lease again, under a new run and with another test generation.
    async fn make_ready(&self, id: &str) {
        // The test generation belongs to the setup, so its row comes before the holder's own.
        self.log_pass().await;
        let now = util::now();
        let mut soon = self.book().clone();
        if !soon.ready(id, now) {
            return;
        }
        if let Ok(text) = serde_json::to_string(&soon)
            && let Err(e) = self.db.run(move |s| s.set(LEASES, Some(&text))).await
        {
            self.store_failed(&format!("{e:#}"));
        }
        self.book().ready(id, now);
        self.save_leases();
    }

    pub(crate) async fn restore_leases(&self) {
        let text = self.db.run(|s| s.get(LEASES)).await.ok().flatten();
        let mut book: crate::leases::Book = text
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        let now = util::now();
        let (running, last_call) = {
            let l = self.live();
            let run = book.holder().and_then(|h| h.run_id);
            let last = l
                .calls
                .iter()
                .filter(|c| run.is_some() && c.run_id == run)
                .map(|c| c.ts)
                .fold(0.0, f64::max);
            (
                l.active().map(|a| (a.project.clone(), a.name.clone())),
                last,
            )
        };
        book.heard(last_call);
        let ours = book
            .holder()
            .map(|h| (h.project.clone(), h.profile.clone()));
        let was_active = book
            .holder()
            .is_some_and(|h| h.status == LeaseStatus::Active);
        if was_active && ours != running {
            book.end(
                LeaseStatus::Failed,
                "The server was gone when the dashboard came back.",
                now,
            );
        }
        book.resume(now, GRACE_S);
        if let Some(h) = book.holder() {
            *lock(&self.lease_token) = (h.id.clone(), CancellationToken::new());
        }
        let keep = book.holder().and_then(|h| h.run_id);
        *self.book() = book;
        self.abandon_runs(keep).await;
        self.save_leases();
    }

    /// Once a second: note calls in progress, end leases nobody uses, and pass the card on.
    pub(crate) fn keep_leases(&self, now: f64) {
        let (steady, silence) = (util::steady(), self.options.silence_s);
        let holder = self.book().holder().map(|h| h.id.clone());
        let busy = {
            let l = self.live();
            l.call_in_progress(steady, silence) || l.recovering
        } || holder.is_some_and(|h| lock(&self.passes).under_way(&h, steady, silence));
        let ended = {
            let mut book = self.book();
            if let Some(by) = self.clock_moved(now - steady) {
                book.clock_moved(by, now);
            }
            if busy {
                book.heard(now);
            }
            book.expire(now)
        };
        if let Some(l) = ended {
            self.lease_ended(&l);
        }
        self.check_holder();
        self.pass_on();
    }

    /// By how many seconds the PC's clock was set since the last time, when it was. Small corrections add up.
    fn clock_moved(&self, ahead: f64) -> Option<f64> {
        let mut known = lock(&self.clock_ahead);
        let by = ahead - *known.get_or_insert(ahead);
        if by.abs() < 2.0 {
            return None;
        }
        *known = Some(ahead);
        Some(by)
    }

    /// Follows up a lease that has just lost the card: its setup is withdrawn and its run closed.
    pub(crate) fn lease_ended(&self, l: &Lease) {
        {
            let token = lock(&self.lease_token);
            if token.0 == l.id {
                token.1.cancel();
            }
        }
        if let Some(run) = l.run_id {
            self.close_run(run, run_end(l.status), &l.message);
        }
        self.log(&format!(
            "lease {} of {}/{} is over: {:?}. {}",
            l.id, l.project, l.profile, l.status, l.message
        ));
        self.save_leases();
    }

    /// The token that cancels a new holder's setup. The one before has lost the card, so its setup ends here if it has
    /// not already.
    fn new_token(&self, id: &str) -> CancellationToken {
        let token = CancellationToken::new();
        let old = std::mem::replace(&mut *lock(&self.lease_token), (id.into(), token.clone()));
        old.1.cancel();
        token
    }

    /// Ends whatever lease there is. Returns once the book says so; the run closes in the background.
    pub(crate) fn end_lease(&self, status: LeaseStatus, why: &str) {
        let ended = self.book().end(status, why, util::now());
        if let Some(l) = ended {
            self.lease_ended(&l);
        }
    }

    /// Gives a free card to the next in line.
    pub(crate) fn pass_on(&self) {
        // A speed test has the card without a lease.
        if self.live().benching() {
            return;
        }
        let (grant, token) = {
            let mut book = self.book();
            let Some(grant) = book.next(util::now()) else {
                return;
            };
            // While the book is held, so that nobody can end the lease before its setup can be cancelled.
            let token = self.new_token(&grant.lease.id);
            (grant, token)
        };
        self.save_leases();
        self.publish();
        let app = self.arc();
        tokio::spawn(async move { app.prepare(grant, token).await });
    }

    async fn prepare(&self, g: Grant, token: CancellationToken) {
        let id = g.lease.id.clone();
        let done = self.prepare_inner(&g, token).await;
        if let Err(f) = done {
            let ended = self
                .book()
                .end_if(&id, LeaseStatus::Failed, &f.error, util::now());
            if let Some(l) = ended {
                self.lease_ended(&l);
            }
        }
        self.save_leases();
        self.publish();
        self.pass_on();
    }

    async fn prepare_inner(&self, g: &Grant, token: CancellationToken) -> Act {
        let t = self
            .projects
            .resolve(&g.lease.profile, Some(&g.lease.project))?;
        self.book().set_target(&g.lease.id, &t);
        self.open_run(&g.lease, &g.name, &t).await;
        let plan = self.plan(&t)?;
        let (app, id) = (self.arc(), g.lease.id.clone());
        self.act(token, async move {
            // Looked at again here: a watched server may have started while this waited.
            app.blocked(&t).await?;
            app.step("Estimating memory");
            let fit = app.estimate(&t).await;
            if fit.verdict == "spills" {
                app.book().note(&id, &format!("Warning: {}", fit.text));
            }
            must_be_ready(&app.set_up(&plan).await?)?;
            app.make_ready(&id).await;
            Ok(())
        })
        .await
    }

    pub async fn lease(&self, a: LeaseAsk) -> Result<Lease, No> {
        let ttl_s = a.ttl_s;
        let t = self.projects.resolve(&a.profile, Some(&a.project))?;
        let profile = t.profile.name.clone();
        self.plan(&t)?;
        let ask = Ask {
            project: &a.project,
            profile: &profile,
            ttl_s,
            wait: a.wait,
            name: &a.name,
            unattended: t.allow_unattended,
        };
        let held = self
            .book()
            .holder()
            .is_some_and(|h| h.project == a.project && h.profile == profile);
        if !held && let Err(why) = self.blocked(&t).await {
            let l = self.book().refuse(&ask, &why, util::now());
            self.save_leases();
            return Ok(l);
        }
        let (lease, replaced) = self.book().ask(&ask, util::now());
        if let Some(old) = replaced {
            self.lease_ended(&old);
        }
        self.pass_on();
        self.save_leases();
        self.publish();
        let now = self.book().find(&lease.id);
        Ok(now.unwrap_or(lease))
    }

    pub fn lease_by_id(&self, id: &str) -> Result<Lease, No> {
        self.book().find(id).ok_or_else(|| unknown(id))
    }

    pub fn renew(&self, id: &str) -> Result<Lease, No> {
        let r = self
            .book()
            .renew(id, util::now())
            .ok_or_else(|| unknown(id))?;
        self.save_leases();
        self.publish();
        r.map_err(|l| {
            format!(
                "This lease is over ({}). Ask for a new one. {}",
                word(l.status),
                l.message
            )
            .trim()
            .into()
        })
    }

    pub fn release(&self, id: &str) -> Result<Lease, No> {
        let r = self.book().release(id, util::now());
        let l = match r {
            Released::Unknown => return Err(unknown(id)),
            Released::AlreadyOver(l) => return Ok(l),
            Released::Waiting(l) => l,
            Released::Holder(l) => {
                self.lease_ended(&l);
                l
            }
        };
        self.save_leases();
        self.pass_on();
        self.publish();
        Ok(l)
    }

    pub fn allow(&self, id: &str) -> Result<Lease, No> {
        self.book().allow(id).ok_or_else(|| unknown(id))??;
        self.pass_on();
        self.save_leases();
        self.publish();
        self.lease_by_id(id)
    }

    pub fn deny(&self, id: &str) -> Result<Lease, No> {
        self.book()
            .deny(id, util::now())
            .ok_or_else(|| unknown(id))??;
        self.save_leases();
        self.publish();
        self.lease_by_id(id)
    }

    // ---- actions of the page

    /// A lease some project asked for, as opposed to one that came with an old-style setup.
    fn asked_for(&self) -> Option<Lease> {
        self.book().holder().filter(|h| !h.implicit).cloned()
    }

    fn need_confirm(h: &Lease, what: &str) -> No {
        No::Confirm(format!(
            "Project {} is using the card with profile {}. {what} Do it anyway?",
            h.project, h.profile
        ))
    }

    fn not_during_a_speed_test(&self) -> Act {
        if self.live().benching() {
            return Err("A speed test is running. Cancel it first.".into());
        }
        Ok(())
    }

    pub async fn start(&self, confirm: bool) -> Result<Value, No> {
        self.not_during_a_speed_test()?;
        // Already running: the start changes nothing, so it disturbs nobody.
        let running = self.live().phase == Phase::Running;
        if !running && let Some(h) = self.asked_for() {
            if !confirm {
                return Err(Self::need_confirm(
                    &h,
                    "A plain start would replace its setup.",
                ));
            }
            self.end_lease(
                LeaseStatus::Failed,
                "The user started the server without this profile.",
            );
        }
        let app = self.arc();
        let stops = self.book().stops();
        let r = self
            .act(CancellationToken::new(), async move {
                let started = app.start_server(app.plain_start()).await?;
                if !started.already {
                    app.end_lease(
                        LeaseStatus::Released,
                        "The server was started without this profile.",
                    );
                }
                app.book().end_hold(stops);
                app.save_leases();
                Ok(started)
            })
            .await?;
        Ok(json!({"ok": true, "already": r.already, "pid": r.pid}))
    }

    /// Works at any moment: cancels whatever is running and ends the server.
    pub async fn stop(&self, confirm: bool) -> Result<Value, No> {
        if let Some(h) = self.asked_for()
            && !confirm
        {
            return Err(Self::need_confirm(&h, "Stopping ends its run."));
        }
        self.book().hold(util::now());
        let app = self.arc();
        // Cancelled first, so nothing it was doing can bring the lease or the server back.
        let stopping = self
            .sup
            .stop_then(async move { app.stop_server(STOP_LIMIT).await });
        let asked = self.asked_for().is_some();
        let status = if asked {
            LeaseStatus::Failed
        } else {
            LeaseStatus::Released
        };
        self.end_lease(status, "Stop was pressed.");
        self.save_leases();
        let r = settle(stopping.await);
        self.live().step.clear();
        self.refresh().await;
        Ok(json!({"ok": true, "already": r?}))
    }

    pub async fn load(&self, model: String, confirm: bool) -> Result<Value, No> {
        self.not_during_a_speed_test()?;
        let up = self
            .live()
            .model(&model)
            .is_some_and(|m| m.status == "loaded");
        if !up
            && !confirm
            && let Some(h) = self.asked_for()
        {
            return Err(Self::need_confirm(
                &h,
                "Loading another model takes memory from it.",
            ));
        }
        let app = self.arc();
        let already = self
            .act(CancellationToken::new(), async move {
                app.load_model(&model).await
            })
            .await?;
        Ok(if already {
            json!({"ok": true, "already": true})
        } else {
            json!({"ok": true})
        })
    }

    pub async fn unload(&self, model: String, confirm: bool) -> Result<Value, No> {
        self.not_during_a_speed_test()?;
        self.unloading(&[&model], confirm)?;
        let app = self.arc();
        let already = self
            .act(CancellationToken::new(), async move {
                app.unload_model(&model).await
            })
            .await?;
        Ok(if already {
            json!({"ok": true, "already": true})
        } else {
            json!({"ok": true})
        })
    }

    /// Unloading a model of the holder's profile ends its lease, once the user has confirmed.
    fn unloading(&self, models: &[&str], confirm: bool) -> Result<(), No> {
        let in_use = |id: &&&str| {
            self.live()
                .model(id)
                .is_some_and(|m| ["loaded", "loading"].contains(&m.status.as_str()))
        };
        let Some(h) = self.asked_for() else {
            return Ok(());
        };
        let used: Vec<&&str> = models.iter().filter(in_use).collect();
        if used.is_empty() {
            return Ok(());
        }
        if !confirm {
            return Err(Self::need_confirm(&h, "Unloading may break its next call."));
        }
        let profile = self.target_of(&h).map(|t| t.profile).unwrap_or_default();
        if used
            .iter()
            .any(|id| profile.models.iter().any(|m| m.id == ***id))
        {
            self.end_lease(LeaseStatus::Failed, "The user unloaded its model.");
        }
        Ok(())
    }

    pub async fn unload_all(&self, confirm: bool) -> Result<Value, No> {
        self.not_during_a_speed_test()?;
        self.require_running()?;
        let ids: Vec<String> = self.live().models.iter().map(|m| m.id.clone()).collect();
        self.unloading(&ids.iter().map(String::as_str).collect::<Vec<_>>(), confirm)?;
        let app = self.arc();
        let n = self
            .act(CancellationToken::new(), async move {
                app.require_running()?;
                let all = app.router.models().await.map_err(|_| {
                    Fail::from("Could not read the model list. Try again, or stop the server.")
                })?;
                let mut errors = vec![];
                let mut n = 0;
                for m in all
                    .iter()
                    .filter(|m| ["loaded", "loading"].contains(&m.status.as_str()))
                {
                    n += 1;
                    if let Err(f) = app.unload_model(&m.id).await {
                        errors.push(format!("{}: {}", m.id, f.error));
                    }
                }
                if errors.is_empty() {
                    Ok(n)
                } else {
                    Err(errors.join("; ").into())
                }
            })
            .await?;
        Ok(json!({"ok": true, "count": n}))
    }

    /// The old way to set up a profile. The project it belongs to gets a lease nobody has to renew.
    pub async fn apply(&self, name: &str, confirm: bool) -> Result<Value, No> {
        self.not_during_a_speed_test()?;
        let t = self.projects.resolve(name, None)?;
        let plan = self.plan(&t)?;
        self.blocked(&t).await?;
        let (lease, token) = {
            let mut book = self.book();
            let holder = book.holder().cloned();
            if let Some(h) = holder.as_ref().filter(|h| h.project != t.project)
                && !confirm
            {
                return Err(Self::need_confirm(
                    h,
                    "Setting up another project's profile ends that.",
                ));
            }
            // The holder setting up its own profile again keeps its lease, and so does a second press of the button.
            let same = |h: &Lease| h.project == t.project && h.profile == t.profile.name;
            match holder.filter(|h| same(h) && (!h.implicit || h.status == LeaseStatus::Preparing))
            {
                Some(_) => (None, lock(&self.lease_token).1.child_token()),
                None => {
                    let (lease, pushed) =
                        book.take(&t.project, &t.profile.name, IMPLICIT_TTL_S, util::now());
                    book.set_target(&lease.id, &t);
                    let token = self.new_token(&lease.id);
                    drop(book);
                    if let Some(old) = pushed {
                        self.lease_ended(&old);
                    }
                    (Some(lease), token)
                }
            }
        };
        self.save_leases();
        if let Some(l) = &lease {
            self.open_run(l, "", &t).await;
        }
        let app = self.arc();
        let id = lease.map(|l| l.id);
        let of_lease = id.clone();
        let r = self
            .act(token, async move {
                let done = app.set_up(&plan).await?;
                // Decided inside the queue, so the lease is active before the next action begins.
                if let Some(id) = &of_lease
                    && done.check.ready
                {
                    app.make_ready(id).await;
                }
                Ok(done)
            })
            .await;
        let why = match &r {
            Ok(d) => must_be_ready(d).err(),
            Err(f) => Some(f.clone()),
        };
        if let (Some(f), Some(id)) = (&why, &id) {
            let ended = self
                .book()
                .end_if(id, LeaseStatus::Failed, &f.error, util::now());
            if let Some(l) = ended {
                self.lease_ended(&l);
            }
        }
        self.save_leases();
        self.publish();
        let d = r?;
        let mut out = json!({
            "ok": d.check.ready, "restarted": d.restarted, "record_file": d.record["file"], "record": d.record,
            "lease": id,
        });
        if let Some(f) = why {
            out["error"] = f.error.into();
        }
        Ok(out)
    }

    /// Whether the user has to confirm an action on a model that is in use, or on the defaults of all of them.
    pub(crate) fn settings_disturb(&self, model: &str) -> Option<No> {
        let h = self.asked_for()?;
        let l = self.live();
        let used = |m: &&Model| m.status == "loaded" && (model == "*" || m.id == model);
        l.models.iter().find(used)?;
        Some(Self::need_confirm(
            &h,
            "Changing the settings reloads its model.",
        ))
    }

    /// The card for a speed test: any holder has to be confirmed away, implicit or not.
    pub(crate) fn take_for_bench(&self, confirm: bool) -> Result<(), No> {
        let holder = self.book().holder().cloned();
        if let Some(h) = holder {
            if !confirm {
                return Err(Self::need_confirm(
                    &h,
                    "A speed test takes the card from it.",
                ));
            }
            self.end_lease(LeaseStatus::Failed, "The user started a speed test.");
        }
        Ok(())
    }

    pub(crate) fn holder_target(&self) -> Option<(Lease, Result<Target, String>)> {
        let h = self.book().holder().cloned()?;
        let t = self.target_of(&h);
        Some((h, t))
    }

    /// The holder's profile as its file says now. While the file cannot be used, for example because someone is just
    /// editing it, what it said when the card was given still counts.
    pub(crate) fn target_of(&self, holder: &Lease) -> Result<Target, String> {
        self.projects
            .resolve(&holder.profile, Some(&holder.project))
            .or_else(|e| self.book().target(&holder.id).ok_or(e))
    }
}

fn word(s: LeaseStatus) -> String {
    format!("{s:?}").to_lowercase()
}

fn unknown(id: &str) -> No {
    No::NotFound(format!(
        "There is no lease {id}. Ask for one with POST /api/lease."
    ))
}
