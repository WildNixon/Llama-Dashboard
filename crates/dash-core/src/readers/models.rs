//! The router's model list, and each loaded model's slots and counters.
use crate::{app::App, live::Reading, util};
use dash_engine::{
    client::{Client, RouterModel},
    ini::Ini,
};
use dash_types::{Model, Phase};
use std::{sync::Arc, time::Duration};

/// Past this a server counts as not answering, though we go on waiting for its answer.
const PATIENCE: Duration = Duration::from_millis(1500);
/// b9524 answers `/slots` only between batches. Waiting is better than asking again: each question joins its queue.
const LONGEST: Duration = Duration::from_secs(10);

struct Busy(Arc<App>, String);

impl Busy {
    fn take(app: &App, key: &str) -> Option<Self> {
        crate::app::lock(&app.being_read)
            .insert(key.into())
            .then(|| Self(app.arc(), key.into()))
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        crate::app::lock(&self.0.being_read).remove(&self.1);
    }
}

fn entry(m: &RouterModel) -> Option<Model> {
    let path = m.path.clone()?;
    let size = std::fs::metadata(&path).ok().map(|f| f.len());
    Some(Model {
        id: m.id.clone(),
        path,
        size,
        status: if m.failed {
            "failed".into()
        } else {
            m.status.clone()
        },
        exit_code: m.exit_code,
        missing: size.is_none(),
        ctx: m.ctx_per_slot,
        slots_conf: m.slots,
        vision: m.vision,
        port: m.port.filter(|p| *p > 0),
        load_progress: m.load_progress,
        memory: m.memory.clone(),
        ..Model::default()
    })
}

/// How many models should have a process of their own.
pub(crate) fn up<'a>(statuses: impl Iterator<Item = &'a str>) -> usize {
    statuses
        .filter(|s| ["loaded", "loading"].contains(s))
        .count()
}

impl App {
    pub(crate) async fn models_pass(&self) {
        let _one_at_a_time = self.models_gate.lock().await;
        let ini = self.ini().ok();
        let (phase, pid) = {
            let mut l = self.live();
            l.defaults = ini.as_ref().map(|i| i.defaults()).unwrap_or_default();
            (l.phase, l.pid)
        };
        if phase == Phase::Running {
            let list = tokio::time::timeout(Duration::from_secs(2), self.router.models()).await;
            if self.live().pid != pid {
                return;
            }
            match list {
                Ok(Ok(raw)) => self.take_models(raw, pid).await,
                // The last values stay, marked as not answering.
                _ => {
                    let mut l = self.live();
                    l.responsive = false;
                    let loaded: Vec<String> = l
                        .models
                        .iter()
                        .filter(|m| m.status == "loaded")
                        .map(|m| m.id.clone())
                        .collect();
                    for id in loaded {
                        l.readings.entry(id).or_default().failed(util::steady());
                    }
                    if l.models.is_empty() {
                        drop(l);
                        self.list_from(ini);
                    }
                }
            }
        } else {
            self.list_from(ini);
        }
        let mut l = self.live();
        l.read_at = util::now();
        l.ready = true;
    }

    /// Not running: what models.ini would offer.
    fn list_from(&self, ini: Option<Ini>) {
        let Some(ini) = ini else { return };
        let died = self.live().died_loading.clone();
        let models = ini
            .models()
            .into_iter()
            .map(|m| {
                let size = std::fs::metadata(&m.path).ok().map(|f| f.len());
                Model {
                    status: if died.contains(&m.id) {
                        "failed".into()
                    } else {
                        "unloaded".into()
                    },
                    id: m.id,
                    path: m.path,
                    size,
                    missing: size.is_none(),
                    ctx: m.settings.ctx,
                    slots_conf: m.settings.slots,
                    vision: m.mmproj.is_some(),
                    ..Model::default()
                }
            })
            .collect();
        self.live().models = models;
    }

    async fn take_models(&self, raw: Vec<RouterModel>, pid: Option<u32>) {
        let now = util::now();
        let mut models: Vec<Model> = raw.iter().filter_map(entry).collect();
        self.reap_dead_loaders(&mut models, now).await;
        self.know_build().await;
        let reads: Vec<_> = {
            let mut guard = self.live();
            let l = &mut *guard;
            if l.pid != pid || l.phase != Phase::Running {
                return;
            }
            l.responsive = true;
            for m in &mut models {
                let Some(until) = l.unloading.get(&m.id).copied() else {
                    continue;
                };
                if ["loaded", "loading"].contains(&m.status.as_str()) && now < until {
                    m.status = "unloading".into();
                } else {
                    l.unloading.remove(&m.id);
                }
            }
            l.args = raw.into_iter().map(|m| (m.id, m.args)).collect();
            let ports: Vec<_> = models
                .iter()
                .filter(|m| m.status == "loaded")
                .map(|m| (m.id.clone(), m.port))
                .collect();
            // A reload gives a model a new port, and old figures would be wrong for it.
            let same = |k: &str, r: Option<&Reading>| {
                k.starts_with(crate::live::WATCH_KEY)
                    || ports
                        .iter()
                        .any(|(id, p)| id == k && r.is_none_or(|r| *p == r.port))
            };
            l.recent.retain(|k, _| same(k, l.readings.get(k)));
            l.readings.retain(|k, r| same(k, Some(r)));
            ports
                .into_iter()
                .map(|(id, port)| (l.readings.contains_key(&id), id, port))
                .collect()
        };
        let mut first = vec![];
        for (seen, id, port) in reads {
            let app = self.arc();
            let task = tokio::spawn(async move {
                app.read_server(
                    &id.clone(),
                    Client::new(app.cfg.router_url()),
                    Some(id),
                    port,
                )
                .await;
            });
            if !seen {
                first.push(task);
            }
        }
        // A model is shown as loaded together with its first figures, when it gives them soon.
        if !first.is_empty() {
            let all = futures_util::future::join_all(first);
            let _ = tokio::time::timeout(Duration::from_millis(900), all).await;
        }
        {
            let mut l = self.live();
            if l.pid != pid || l.phase != Phase::Running {
                return;
            }
            l.models = models;
        }
        // At once, so that a model's process is known, and ended with its server, from its first second on.
        if self.children_may_differ() {
            self.look_for_children().await;
        }
    }

    /// Asks the server which build it is, once for each start.
    pub(crate) async fn know_build(&self) {
        let pid = {
            let l = self.live();
            if l.build.is_some() {
                return;
            }
            l.pid
        };
        let props = tokio::time::timeout(Duration::from_secs(1), self.router.props(None)).await;
        let Ok(Ok(props)) = props else { return };
        let mut l = self.live();
        if l.pid == pid {
            l.build = props["build_info"].as_str().map(str::to_string);
        }
    }

    /// b9524 can leave a model on `loading` for ever after its process died. A loading model whose own port stays
    /// closed for 3 s, while there are fewer processes than models, has none behind it: clear it with an unload and
    /// show it as failed.
    async fn reap_dead_loaders(&self, models: &mut [Model], now: f64) {
        let up = up(models.iter().map(|m| m.status.as_str()));
        for m in models {
            if m.status != "loading" {
                let mut l = self.live();
                l.closed_since.retain(|k, _| k.0 != m.id);
                if m.status == "unloaded" && l.died_loading.contains(&m.id) {
                    m.status = "failed".into();
                }
                continue;
            }
            let Some(port) = m.port else { continue };
            let key = (m.id.clone(), port);
            if util::port_open(&self.cfg.host, port, Duration::from_millis(200)).await {
                self.live().closed_since.remove(&key);
                continue;
            }
            let first = *self.live().closed_since.entry(key).or_insert(now);
            if now - first >= 3.0 && self.a_process_is_missing(up).await {
                let _ =
                    tokio::time::timeout(Duration::from_secs(5), self.router.unload(&m.id)).await;
                self.live().died_loading.insert(m.id.clone());
                m.status = "failed".into();
                self.log(&format!("model {} died while loading; cleared", m.id));
            }
        }
    }

    /// Whether fewer models have a process than the router says. A port that stays closed alone proves nothing: a process
    /// can take long before it opens one. False when the system does not say.
    pub(crate) async fn a_process_is_missing(&self, up: usize) -> bool {
        let Some(server) = self.live().server() else {
            return false;
        };
        let children = self.children_of(server).await;
        children.is_some_and(|c| c.len() < up)
    }

    /// Slots and counters of one server or one model behind the router.
    pub(crate) async fn read_server(
        &self,
        key: &str,
        client: Client,
        model: Option<String>,
        port: Option<u16>,
    ) {
        let Some(_busy) = Busy::take(self, key) else {
            return;
        };
        let model = model.as_deref();
        let slots = async {
            let read = client.slots(model, LONGEST);
            tokio::pin!(read);
            let answer = match tokio::time::timeout(PATIENCE, &mut read).await {
                Ok(a) => a,
                Err(_) => {
                    self.reading(key, port, |r| r.failed(util::steady()));
                    self.publish();
                    read.await
                }
            };
            let Ok(raw) = answer else {
                self.reading(key, port, |r| r.failed(util::steady()));
                return;
            };
            // Work the first speed out before showing it, instead of showing 0 until the next reading.
            let mut next = self.reading_of(key, port);
            if next.stats.busy > 0 && !raw.iter().any(|s| s.busy) {
                // A call has just ended. Its row gives the speed that is shown beside "idle".
                self.log_pass().await;
            }
            if !next.slots(&raw, util::now()) {
                self.reading(key, port, |r| _ = r.slots(&raw, util::now()));
                self.publish();
                return;
            }
            // Another call may have taken the slot meanwhile, so more than once.
            for _ in 0..3 {
                tokio::time::sleep(Duration::from_millis(300)).await;
                let Ok(again) = client.slots(model, PATIENCE).await else {
                    self.reading(key, port, |r| r.failed(util::steady()));
                    self.publish();
                    return;
                };
                if !next.slots(&again, util::now()) {
                    break;
                }
            }
            self.reading(key, port, move |r| {
                let counters = r.counters.clone();
                *r = next;
                if let Some(m) = counters {
                    r.metrics(m);
                }
            });
            self.publish();
        };
        let metrics = async {
            if let Ok(m) = client.metrics(model, LONGEST).await {
                self.counters(key, port, &m);
                let waiting = m.deferred;
                let before = self.reading_of(key, port).stats.tokens_out;
                if m.out_tokens as u64 != before {
                    // These count finished calls, so here too the row comes first.
                    self.log_pass().await;
                }
                self.reading(key, port, |r| r.metrics(m));
                let mut l = self.live();
                l.recent
                    .entry(key.into())
                    .or_default()
                    .queued(waiting, util::now());
            }
        };
        tokio::join!(slots, metrics);
        if model.is_some() {
            let mut guard = self.live();
            let l = &mut *guard;
            if let Some(r) = l.readings.get(key) {
                l.recent.entry(key.into()).or_default().add(&r.stats);
            }
        }
        self.publish();
    }

    /// Reads a model again because one of its calls has just ended. Without this it would be shown at work until the
    /// next round, and after a long prompt on b9524 the answer that is still on its way is older than the end.
    pub(crate) fn read_soon(&self, model: &str) {
        let port = {
            let l = self.live();
            let Some(m) = l.model(model).filter(|m| m.status == "loaded") else {
                return;
            };
            m.port
        };
        if !crate::app::lock(&self.read_next).insert(model.into()) {
            return;
        }
        let (app, id) = (self.arc(), model.to_string());
        tokio::spawn(async move {
            let end = util::now() + LONGEST.as_secs_f64();
            while crate::app::lock(&app.being_read).contains(&id) && util::now() < end {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            crate::app::lock(&app.read_next).remove(&id);
            let client = Client::new(app.cfg.router_url());
            app.read_server(&id.clone(), client, Some(id), port).await;
        });
    }

    fn reading_of(&self, key: &str, port: Option<u16>) -> Reading {
        let l = self.live();
        l.readings
            .get(key)
            .filter(|r| r.port == port)
            .cloned()
            .unwrap_or_default()
    }

    fn reading(&self, key: &str, port: Option<u16>, change: impl FnOnce(&mut Reading)) {
        let mut l = self.live();
        let r = l.readings.entry(key.into()).or_default();
        if r.port != port {
            *r = Reading::default();
        }
        change(r);
        r.port = port;
    }
}
