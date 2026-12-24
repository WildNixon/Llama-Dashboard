//! After a crash of the server during a run: try again a few times, if the project allows it, then give up cleanly.
use crate::{app::App, server::CHANGE_LIMIT, setup::must_be_ready};
use dash_types::*;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

impl App {
    /// Called once for each crash. Never by Stop, which leaves the phase at `stopping`.
    pub(crate) fn after_crash(&self, what: &str) {
        let Some((lease, target)) = self.holder_target() else {
            return;
        };
        self.event(Severity::Problem, "crash", what);
        // While a profile is being set up, that action fails by itself and says why.
        if lease.status != LeaseStatus::Active || self.live().recovering {
            return;
        }
        if !target.is_ok_and(|t| t.auto_restart) {
            self.end_lease(LeaseStatus::Failed, what);
            return;
        }
        self.live().recovering = true;
        let app = self.arc();
        let stop = self.sup.until_stop();
        tokio::spawn(async move {
            tokio::select! {
                () = stop.cancelled() => {}
                () = app.recover(&lease) => {}
            }
            app.live().recovering = false;
            app.publish();
        });
    }

    /// Catches a crash that fell between the end of a setup and the lease becoming active.
    pub(crate) fn check_holder(&self) {
        let active = self
            .book()
            .holder()
            .is_some_and(|h| h.status == LeaseStatus::Active);
        if !active || self.sup.busy() {
            return;
        }
        let gone = {
            let l = self.live();
            (matches!(l.phase, Phase::Crashed | Phase::Stopped) && !l.recovering)
                .then(|| l.message.clone())
        };
        if let Some(what) = gone {
            self.after_crash(if what.is_empty() {
                "The server is no longer running."
            } else {
                &what
            });
        }
    }

    async fn recover(&self, lease: &Lease) {
        let tries = self.options.restart_waits_s.len();
        let mut why = String::new();
        loop {
            let n = self.live().restarts as usize;
            if n >= tries {
                break;
            }
            let wait = self.options.restart_waits_s[n];
            self.book().note(
                &lease.id,
                &format!(
                    "The server crashed. Restart {} of {tries} in {wait} s.",
                    n + 1
                ),
            );
            self.publish();
            tokio::time::sleep(Duration::from_secs_f64(wait)).await;
            if self.book().holder().is_none_or(|h| h.id != lease.id) {
                return;
            }
            self.live().restarts += 1;
            self.event(
                Severity::Warning,
                "restart",
                &format!(
                    "Restarting the server after a crash, try {} of {tries}.",
                    n + 1
                ),
            );
            let again = self
                .projects
                .resolve(&lease.profile, Some(&lease.project))
                .and_then(|t| self.plan(&t));
            let token = crate::app::lock(&self.lease_token).1.child_token();
            let done = match again {
                Ok(plan) => {
                    let app = self.arc();
                    self.act(
                        token,
                        async move { must_be_ready(&app.set_up(&plan).await?) },
                    )
                    .await
                }
                Err(e) => Err(e.into()),
            };
            match done {
                Ok(()) => {
                    // A crash between the test and here has been left to us.
                    if self.live().phase == Phase::Running {
                        self.book().note(
                            &lease.id,
                            &format!("Restarted after a crash ({} of {tries}).", n + 1),
                        );
                        self.save_leases();
                        return;
                    }
                    why = "The server crashed again.".into();
                }
                Err(f) if f.cancelled => return,
                Err(f) => why = f.error,
            }
        }
        if self.book().holder().is_none_or(|h| h.id != lease.id) {
            return;
        }
        let text = format!("Gave up after {tries} restarts. {why}");
        // Ended first, so the next project does not start on a server that is about to be stopped.
        self.end_lease(LeaseStatus::Failed, text.trim());
        let app = self.arc();
        let _ = self
            .act(CancellationToken::new(), async move {
                app.stop_server(CHANGE_LIMIT).await
            })
            .await;
        self.live().message = text.trim().into();
    }
}
