//! What the gateway needs from the core: who may call, which model a role means, and giving the log's row for a call
//! what only the gateway knows. The bytes themselves pass through dash-server.
use crate::{
    app::{App, lock},
    util,
};
use dash_types::*;
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

/// How long to look for a finished call's row in the log.
const LOOK_FOR_S: f64 = 15.0;
/// The log's clock can be this much off, and its lines come after the client has its answer.
const SLACK_S: f64 = 1.5;

#[derive(Default)]
pub struct Gateway {
    waiting: Mutex<Vec<GatewayCall>>,
    /// Rows already given to a call.
    matched: Mutex<HashSet<i64>>,
}

/// One call that went through the gateway, as the gateway saw it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GatewayCall {
    pub project: String,
    pub model: String,
    pub started: f64,
    pub ended: f64,
    /// None when the answer was not streamed, so nothing marks the first token.
    pub ttft_ms: Option<f64>,
    /// From the server's own answer, when it says.
    pub out_tokens: Option<u64>,
    pub prompt_tokens: Option<u64>,
}

#[derive(Debug, PartialEq)]
pub enum Closed {
    UnknownProject(String),
    NotHolder(String),
}

/// The calls under way.
#[derive(Default)]
pub struct Passes {
    /// The lease each came in on, and when the server last sent something for it, by `util::steady`.
    open: HashMap<u64, (String, f64)>,
    count: u64,
}

impl Passes {
    fn open(&mut self, lease: &str, now: f64) -> u64 {
        self.count += 1;
        self.open.insert(self.count, (lease.into(), now));
        self.count
    }

    /// Whether a call keeps this lease alive. A long answer that comes in one piece is silent here for all its time;
    /// then the model's own readings say that it moves, as for a call made without the gateway.
    pub fn under_way(&self, lease: &str, now: f64, silence: f64) -> bool {
        let mut open = self.open.values();
        open.any(|(l, heard)| l == lease && now - heard < silence)
    }
}

/// Keeps the lease alive while a call is under way.
pub struct Pass {
    app: Arc<App>,
    id: u64,
}

impl Pass {
    /// The server has sent something.
    pub fn heard(&self) {
        if let Some(p) = lock(&self.app.passes).open.get_mut(&self.id) {
            p.1 = util::steady();
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        let ended = lock(&self.app.passes).open.remove(&self.id);
        if let Some((lease, _)) = ended {
            self.app.book().heard_from(&lease, util::now());
        }
    }
}

impl App {
    /// Lets a project's call through when it holds the card.
    pub fn enter_gateway(&self, project: &str) -> Result<Pass, Closed> {
        if !self.projects.exists(project) {
            return Err(Closed::UnknownProject(format!(
                "There is no project named '{project}'. Add projects/{project}.toml."
            )));
        }
        let holder = self.book().holder().cloned();
        match holder {
            Some(h) if h.project == project && h.status == LeaseStatus::Active => {
                self.book().heard_from(&h.id, util::now());
                let id = lock(&self.passes).open(&h.id, util::steady());
                Ok(Pass {
                    app: self.arc(),
                    id,
                })
            }
            Some(h) if h.project == project => Err(Closed::NotHolder(format!(
                "Project {project}'s lease is not ready yet. Wait until it is active."
            ))),
            Some(h) => Err(Closed::NotHolder(format!(
                "Project {} holds the card. Ask for a lease with POST /api/lease and wait until it is active.",
                h.project
            ))),
            None => Err(Closed::NotHolder(format!(
                "Project {project} holds no lease. Ask for one with POST /api/lease and wait until it is active."
            ))),
        }
    }

    /// The model id behind a role of the project's active profile; anything else is a model id already.
    pub fn model_of_role(&self, project: &str, model: &str) -> String {
        let holder = self
            .book()
            .holder()
            .filter(|h| h.project == project)
            .cloned();
        let target = holder.and_then(|h| self.projects.resolve(&h.profile, Some(project)).ok());
        let models = target.map(|t| t.profile.models).unwrap_or_default();
        // A model's own id wins over a role of the same name.
        if models.iter().any(|m| m.id == model) {
            return model.into();
        }
        models
            .into_iter()
            .find(|m| !m.role.is_empty() && m.role == model)
            .map_or(model.into(), |m| m.id)
    }

    pub fn gateway_done(&self, c: GatewayCall) {
        lock(&self.gateway.waiting).push(c);
        self.match_gateway();
    }

    /// Gives finished gateway calls to the rows the log made for them, so each stays one row.
    pub(crate) fn match_gateway(&self) {
        let mut waiting = lock(&self.gateway.waiting);
        if waiting.is_empty() {
            return;
        }
        let now = util::now();
        let mut matched = lock(&self.gateway.matched);
        waiting.sort_by(|a, b| a.ended.total_cmp(&b.ended));
        waiting.retain(|g| {
            let mut l = self.live();
            let Some(at) = find_row(l.calls.make_contiguous(), g, &matched) else {
                return now - g.ended < LOOK_FOR_S;
            };
            let row = &mut l.calls[at];
            matched.insert(row.id);
            row.project = Some(g.project.clone());
            // Without a stream there is no first-token time; the log's own figure stays.
            if let Some(ms) = g.ttft_ms {
                row.ttft_ms = Some(ms);
                row.ttft_exact = true;
                let (id, project) = (row.id, g.project.clone());
                drop(l);
                self.store(move |s| s.enrich_call(id, &project, ms));
            }
            false
        });
        let kept: HashSet<i64> = self.live().calls.iter().map(|c| c.id).collect();
        matched.retain(|id| kept.contains(id));
    }
}

/// The best row for a call: same model, ended when it did, and the same token counts when the server told us.
fn find_row(rows: &[Call], g: &GatewayCall, taken: &HashSet<i64>) -> Option<usize> {
    let fits = |c: &Call| {
        c.source == CallSource::Log
            && !taken.contains(&c.id)
            && c.model == g.model
            && c.ts >= g.started - SLACK_S
            && c.ts <= g.ended + SLACK_S
            && g.out_tokens.is_none_or(|n| n == c.out_tokens)
            && g.prompt_tokens.is_none_or(|n| n == c.prompt_tokens)
    };
    let near = |c: &Call| (c.ts - g.ended).abs();
    rows.iter()
        .enumerate()
        .filter(|(_, c)| fits(c))
        .min_by(|a, b| near(a.1).total_cmp(&near(b.1)))
        .map(|(i, _)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, ts: f64, out: u64) -> Call {
        Call {
            id,
            ts,
            model: "m".into(),
            out_tokens: out,
            prompt_tokens: 5,
            ..Call::default()
        }
    }

    #[test]
    fn a_silent_call_keeps_only_its_own_lease_and_not_for_ever() {
        let mut p = Passes::default();
        let one = p.open("one", 10.0);
        assert!(p.under_way("one", 909.0, 900.0));
        assert!(!p.under_way("two", 10.0, 900.0), "the next holder's lease");
        assert!(!p.under_way("one", 910.0, 900.0));
        p.open.get_mut(&one).unwrap().1 = 905.0;
        assert!(p.under_way("one", 1800.0, 900.0), "it goes on");
        p.open.remove(&one);
        assert!(!p.under_way("one", 905.0, 900.0));
    }

    #[test]
    fn a_call_finds_its_own_row() {
        let rows = [
            row(1, 10.0, 30),
            row(2, 10.1, 40),
            row(3, 10.2, 40),
            row(4, 50.0, 40),
        ];
        let g = GatewayCall {
            model: "m".into(),
            started: 9.0,
            ended: 10.25,
            out_tokens: Some(40),
            ..Default::default()
        };
        let mut taken = HashSet::new();
        assert_eq!(find_row(&rows, &g, &taken), Some(2));
        taken.insert(3);
        assert_eq!(find_row(&rows, &g, &taken), Some(1));
        taken.insert(2);
        assert_eq!(
            find_row(&rows, &g, &taken),
            None,
            "a different count or time is another call"
        );
        assert_eq!(
            find_row(
                &rows,
                &GatewayCall {
                    model: "x".into(),
                    ..g
                },
                &HashSet::new()
            ),
            None
        );
    }
}
