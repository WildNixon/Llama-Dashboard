//! Whether the server's process is there: adopts one that appeared, notices one that died.
use crate::{app::App, server, util};
use dash_platform::{Look, Platform, ProcId};
use dash_types::Phase;
use std::{collections::HashMap, time::Duration};

/// What the system would not say is None. That is no sign that anything has ended.
struct Seen {
    listeners: Option<HashMap<u16, u32>>,
    ours_alive: Option<bool>,
    exit: Option<i64>,
    /// One of the model processes we know has ended.
    child_gone: bool,
    /// llama-server on the router's port.
    owner: Option<ProcId>,
}

/// The list of all processes is long, so it is read again when something tells of a change, and after this many seconds.
const LIST_AGAIN_S: f64 = 10.0;

impl App {
    pub(crate) async fn process_pass(&self) {
        let _one_at_a_time = self.process_gate.lock().await;
        // Read before looking at the processes: a server started in between must not be judged by an older look.
        let (phase, server, children) = {
            let l = self.live();
            (l.phase, l.server(), l.children.clone())
        };
        let port = self.cfg.router_port;
        let seen = self
            .os(move |s| {
                let listeners = s.listeners();
                // The process itself is asked, not the list: a list can fail or miss it.
                let ours_alive = server.map_or(Some(false), |id| s.process(id.pid).is(&id));
                let owner = listeners.as_ref().and_then(|l| l.get(&port));
                let owner = owner.and_then(|p| match s.process(*p) {
                    Look::There(p) => s.is_llama(&p.name).then(|| p.id()),
                    _ => None,
                });
                Seen {
                    ours_alive,
                    exit: server
                        .filter(|_| ours_alive == Some(false))
                        .and_then(|id| s.exit_code(id.pid)),
                    child_gone: children
                        .iter()
                        .any(|c| s.process(c.pid).is(c) == Some(false)),
                    owner,
                    listeners,
                }
            })
            .await;
        let Some(seen) = seen else { return };
        if let Some(l) = seen.listeners {
            self.live().listeners = l;
        }
        let gone = seen.ours_alive == Some(false);
        match phase {
            Phase::Running if gone => self.crashed(server, seen.exit).await,
            Phase::Running | Phase::Starting => {
                if seen.child_gone || self.children_may_differ() {
                    self.look_for_children().await;
                }
            }
            // A Stop that ran out of time finishes here.
            Phase::Stopping if gone && !self.sup.busy() => {
                let left = self.live().children.clone();
                let any = self.os(move |s| !server::still_there(s, &left).is_empty());
                if any.await == Some(false) {
                    self.forget_server();
                }
            }
            Phase::Stopped | Phase::Crashed if !self.sup.busy() => {
                if let Some(owner) = seen.owner
                    && self.router_alive(Duration::from_millis(1500)).await
                    && !self.sup.busy()
                {
                    let mut l = self.live();
                    if matches!(l.phase, Phase::Stopped | Phase::Crashed) {
                        l.phase = Phase::Running;
                        l.set_server(owner);
                        l.message.clear();
                        l.started_at = None;
                        l.foreign = true;
                        drop(l);
                        self.log(&format!("adopted llama-server pid {}", owner.pid));
                    }
                }
            }
            _ => {}
        }
    }

    /// Whether there are more or fewer model processes than models that may have one, or it is time to look anyway. One
    /// that unloads or sleeps still has its process: left out, it would hide that of a model that loads meanwhile.
    pub(crate) fn children_may_differ(&self) -> bool {
        let l = self.live();
        let has_none = |s: &str| matches!(s, "unloaded" | "failed");
        l.models.iter().filter(|m| !has_none(&m.status)).count() != l.children.len()
            || util::steady() - l.children_at > LIST_AGAIN_S
    }

    /// The model processes of a server, as they are now. None when the system does not say.
    pub(crate) async fn children_of(&self, server: ProcId) -> Option<Vec<ProcId>> {
        let look = move |s: &dyn Platform| Some(server::children(s, &s.processes()?, server));
        self.os(look).await.flatten()
    }

    pub(crate) async fn look_for_children(&self) {
        let Some(server) = self.live().server() else {
            return;
        };
        let Some(children) = self.children_of(server).await else {
            return;
        };
        let mut l = self.live();
        if l.server() != Some(server) {
            return;
        }
        l.children_at = util::steady();
        if l.children == children {
            return;
        }
        l.children = children.clone();
        drop(l);
        // Remembered so that models left without a router can be found after a restart of the dashboard.
        if let Ok(text) = serde_json::to_string(&children) {
            self.store(move |s| s.set("children", Some(&text)));
        }
    }

    async fn crashed(&self, server: Option<ProcId>, code: Option<i64>) {
        let code = code.map_or(String::new(), |c| format!(" (exit code {c})"));
        let msg = format!("llama-server stopped unexpectedly{code}.");
        let kids = {
            let mut l = self.live();
            if l.phase != Phase::Running || l.server() != server {
                return;
            }
            let kids = l.children.clone();
            l.server_gone(Phase::Crashed, msg.clone());
            kids
        };
        self.os(move |s| {
            kids.into_iter().for_each(|k| s.kill(k, false));
        })
        .await;
        self.clear_pid();
        self.log(&msg);
        self.publish();
        self.after_crash(&msg);
    }
}
