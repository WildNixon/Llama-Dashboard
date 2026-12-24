//! Whether the server's process is there: adopts one that appeared, notices one that died.
use crate::{app::App, server};
use dash_platform::{Look, ProcId};
use dash_types::Phase;
use std::{collections::HashMap, time::Duration};

/// What the system would not say is None. That is no sign that anything has ended.
struct Seen {
    listeners: Option<HashMap<u16, u32>>,
    ours_alive: Option<bool>,
    exit: Option<i64>,
    children: Option<Vec<ProcId>>,
    /// llama-server on the router's port.
    owner: Option<ProcId>,
}

impl App {
    pub(crate) async fn process_pass(&self) {
        let _one_at_a_time = self.process_gate.lock().await;
        // Read before looking at the processes: a server started in between must not be judged by an older look.
        let (phase, server) = {
            let l = self.live();
            (l.phase, l.server())
        };
        let port = self.cfg.router_port;
        let seen = self
            .os(move |s| {
                let (procs, listeners) = (s.processes(), s.listeners());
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
                    children: server
                        .zip(procs)
                        .map(|(id, all)| server::children(s, &all, id)),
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
                if let Some(c) = seen.children {
                    self.keep_children(server, c);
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

    fn keep_children(&self, server: Option<ProcId>, children: Vec<ProcId>) {
        let mut l = self.live();
        if l.server() != server || l.children == children {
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
