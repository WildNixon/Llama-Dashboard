//! Whether the server's process is there: adopts one that appeared, notices one that died.
use crate::{app::App, server};
use dash_types::Phase;
use std::time::Duration;

struct Seen {
    listeners: std::collections::HashMap<u16, u32>,
    ours_alive: bool,
    exit: Option<i64>,
    children: Vec<u32>,
    /// llama-server on the router's port.
    owner: Option<u32>,
}

impl App {
    pub(crate) async fn process_pass(&self) {
        let _one_at_a_time = self.process_gate.lock().await;
        // Read before looking at the processes: a server started in between must not be judged by an older look.
        let (phase, pid) = {
            let l = self.live();
            (l.phase, l.pid)
        };
        let port = self.cfg.router_port;
        let seen = self
            .os(move |s| {
                let (procs, listeners) = (s.processes(), s.listeners());
                let llama = |p: u32| procs.get(&p).is_some_and(|x| s.is_llama(&x.name));
                let ours_alive = pid.is_some_and(llama);
                Seen {
                    ours_alive,
                    exit: pid.filter(|_| !ours_alive).and_then(|p| s.exit_code(p)),
                    children: pid
                        .filter(|_| ours_alive)
                        .map(|p| server::children(s, p))
                        .unwrap_or_default(),
                    owner: listeners.get(&port).copied().filter(|p| llama(*p)),
                    listeners,
                }
            })
            .await;
        let Some(seen) = seen else { return };
        self.live().listeners = seen.listeners;
        match phase {
            Phase::Running if !seen.ours_alive => self.crashed(pid, seen.exit).await,
            Phase::Running | Phase::Starting => self.keep_children(pid, seen.children),
            // A Stop that ran out of time finishes here.
            Phase::Stopping if !seen.ours_alive && !self.sup.busy() => {
                let left = self.live().children.clone();
                let any = self.os(move |s| {
                    let procs = s.processes();
                    left.iter()
                        .any(|p| procs.get(p).is_some_and(|x| s.is_llama(&x.name)))
                });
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
                        l.pid = Some(owner);
                        l.message.clear();
                        l.started_at = None;
                        l.foreign = true;
                        drop(l);
                        self.log(&format!("adopted llama-server pid {owner}"));
                    }
                }
            }
            _ => {}
        }
    }

    fn keep_children(&self, pid: Option<u32>, children: Vec<u32>) {
        let mut l = self.live();
        if l.pid != pid || l.children == children {
            return;
        }
        l.children = children.clone();
        drop(l);
        // Remembered so that models left without a router can be found after a restart of the dashboard.
        if let Ok(text) = serde_json::to_string(&children) {
            self.store(move |s| s.set("children", Some(&text)));
        }
    }

    async fn crashed(&self, pid: Option<u32>, code: Option<i64>) {
        let code = code.map_or(String::new(), |c| format!(" (exit code {c})"));
        let msg = format!("llama-server stopped unexpectedly{code}.");
        let kids = {
            let mut l = self.live();
            if l.phase != Phase::Running || l.pid != pid {
                return;
            }
            let kids = l.children.clone();
            l.server_gone(Phase::Crashed, msg.clone());
            kids
        };
        self.os(move |s| {
            let procs = s.processes();
            for k in kids
                .into_iter()
                .filter(|k| procs.get(k).is_some_and(|p| s.is_llama(&p.name)))
            {
                s.kill(k, false);
            }
        })
        .await;
        self.clear_pid();
        self.log(&msg);
        self.publish();
        self.after_crash(&msg);
    }
}
