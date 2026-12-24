//! Servers on watched ports, which belong to other programs. Only ever read, and stopped when the user asks.
use crate::{
    app::{Act, App},
    config::WatchedPort,
    projects::ANY_WATCHED,
    util,
};
use dash_engine::client::Client;
use dash_types::Watched;
use std::time::{Duration, Instant};

impl App {
    pub(crate) async fn watched_pass(&self) {
        let ports = self.cfg.watched();
        let rows = futures_util::future::join_all(ports.into_iter().map(|w| self.watch(w))).await;
        let started: Vec<Watched> = {
            let mut l = self.live();
            let was = |p: u16| l.watched.iter().find(|w| w.port == p);
            // Nothing is known before the first pass, so nothing has started either.
            let new = rows
                .iter()
                .filter(|w| w.llama && was(w.port).is_some_and(|b| !b.llama))
                .cloned()
                .collect();
            l.watched = rows;
            new
        };
        for w in started {
            self.watched_started(&w);
        }
    }

    async fn watch(&self, w: WatchedPort) -> Watched {
        let mut out = Watched {
            port: w.port,
            name: w.name,
            group: w.group,
            ..Watched::default()
        };
        if !util::port_open(&self.cfg.host, w.port, Duration::from_millis(250)).await {
            self.live().readings.remove(&Self::watch_key(w.port));
            return out;
        }
        out.up = true;
        let owner = self.owner(w.port).await;
        out.pid = owner.as_ref().map(|o| o.0.pid);
        out.llama = owner.as_ref().is_some_and(|o| o.2);
        if !out.llama {
            out.note = format!(
                "in use by {}",
                owner.map_or("another program".into(), |o| o.1)
            );
            return out;
        }
        let client = Client::new(format!("http://{}:{}", self.cfg.host, w.port));
        match tokio::time::timeout(Duration::from_millis(1500), client.props(None)).await {
            Ok(Ok(p)) => {
                let text = |k: &str| {
                    p.get(k)
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                };
                out.model = text("model_path")
                    .map(|p| util::base_name(&p).to_string())
                    .or_else(|| text("model_alias"));
            }
            Ok(Err(e)) if e.code == 503 => out.note = "loading model".into(),
            Ok(Err(e)) if e.code != 0 => {}
            _ => out.note = "not answering".into(),
        }
        let key = Self::watch_key(w.port);
        let app = self.arc();
        let read_key = key.clone();
        let read =
            tokio::spawn(
                async move { app.read_server(&read_key, client, None, Some(w.port)).await },
            );
        // Its own pace: a server that hangs must not hold back the other ports.
        let _ = tokio::time::timeout(Duration::from_millis(600), read).await;
        let l = self.live();
        out.stats = l.stats(&key, util::now());
        if out.model.is_none() {
            out.model = l
                .watched
                .iter()
                .find(|x| x.port == w.port && x.pid == out.pid)
                .and_then(|x| x.model.clone());
        }
        out
    }

    /// Watched ports of these groups where a llama-server is up now.
    pub(crate) async fn blockers(&self, groups: &[String]) -> Vec<u16> {
        let any = groups.iter().any(|g| g == ANY_WATCHED);
        let mut up = vec![];
        for w in self
            .cfg
            .watched()
            .into_iter()
            .filter(|w| any || groups.contains(&w.group))
        {
            if util::port_open(&self.cfg.host, w.port, Duration::from_millis(200)).await
                && self.owner(w.port).await.is_some_and(|o| o.2)
            {
                up.push(w.port);
            }
        }
        up
    }

    pub async fn stop_watched(&self, port: u16) -> Act<bool> {
        if !self.cfg.watched().iter().any(|w| w.port == port) {
            return Err(format!("Port {port} is not a watched port.").into());
        }
        let Some((id, name, llama)) = self.owner(port).await else {
            return Ok(true);
        };
        if !llama {
            return Err(
                format!("Port {port} belongs to {name}, not llama-server. Left alone.").into(),
            );
        }
        self.os(move |s| s.kill(id, true)).await;
        let begun = Instant::now();
        while begun.elapsed() < Duration::from_secs(10) {
            if !util::port_open(&self.cfg.host, port, Duration::from_millis(200)).await {
                self.log(&format!(
                    "stopped watched llama-server pid {} on port {port}",
                    id.pid
                ));
                self.watched_pass().await;
                self.publish();
                return Ok(false);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        Err(
            format!("The server on port {port} did not stop. Close it from its own program.")
                .into(),
        )
    }
}
