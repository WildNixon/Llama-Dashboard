//! The truth about every request, to check a dashboard against.
//! A model process reports each request to its router twice: when it starts and when it ends. So a request that was
//! running when the process was killed still gets its entry.
use crate::log::unix_now;
use serde::{Deserialize, Serialize};
use std::{io::Write, sync::Mutex, time::Duration};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub model: String,
    pub task: i64,
    /// `ok`, `rejected`, `error`, `cancelled` or `truncated`.
    pub status: String,
    /// New prompt tokens processed. Reused ones are not in it.
    pub prompt: u64,
    pub reused: u64,
    pub out: u64,
    /// Null when nothing was drafted, as in a call of one token.
    pub draft: Option<u64>,
    pub draft_accepted: Option<u64>,
    pub started: f64,
    pub ended: f64,
    pub port: u16,
}

/// Where a model process sends its entries.
pub struct Ledger {
    entries: Mutex<Vec<Entry>>,
    running: Mutex<Vec<Entry>>,
    /// Set in a child process.
    router: Option<(u16, reqwest::Client)>,
    file: Option<String>,
}

impl Ledger {
    pub fn new(router_port: Option<u16>) -> Self {
        let file = std::env::var("FAKE_LLAMA_LEDGER")
            .ok()
            .filter(|f| !f.is_empty());
        // A child leaves the old entries to its router.
        let old = match (&file, router_port) {
            (Some(path), None) => std::fs::read_to_string(path).unwrap_or_default(),
            _ => String::new(),
        };
        let entries = old
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect();
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(2))
            .build()
            .unwrap_or_default();
        Ledger {
            entries: Mutex::new(entries),
            running: Mutex::default(),
            router: router_port.map(|port| (port, client)),
            file,
        }
    }

    pub fn all(&self) -> Vec<Entry> {
        lock(&self.entries).clone()
    }

    pub async fn started(&self, entry: Entry) {
        lock(&self.running).push(entry.clone());
        self.tell_router("started", &entry).await;
    }

    /// False when it had already ended, for example because the process was told to stop.
    pub async fn ended(&self, mut entry: Entry) -> bool {
        if entry.ended == 0.0 {
            entry.ended = unix_now();
        }
        if !self.take_running(&entry) {
            return false;
        }
        self.write(&entry);
        lock(&self.entries).push(entry.clone());
        self.tell_router("ended", &entry).await;
        true
    }

    /// Everything still running failed: this process is about to end.
    pub async fn end_all(&self, status: &str) {
        let running = lock(&self.running).clone();
        for mut entry in running {
            entry.status = status.into();
            self.ended(entry).await;
        }
    }

    /// In the router: an entry from a child, which has already written it to the file.
    pub fn note_child(&self, event: &str, entry: Entry) {
        if event == "started" {
            lock(&self.running).push(entry);
        } else if self.take_running(&entry) {
            lock(&self.entries).push(entry);
        }
    }

    /// In the router: the child on `port` is gone, with whatever it was doing.
    pub fn child_died(&self, port: u16) {
        let lost: Vec<Entry> = {
            let mut running = lock(&self.running);
            let (lost, kept) = running.drain(..).partition(|e| e.port == port);
            *running = kept;
            lost
        };
        for mut entry in lost {
            entry.status = "error".into();
            entry.ended = unix_now();
            self.write(&entry);
            lock(&self.entries).push(entry);
        }
    }

    fn take_running(&self, entry: &Entry) -> bool {
        let mut running = lock(&self.running);
        let found = running
            .iter()
            .position(|e| e.port == entry.port && e.task == entry.task);
        found.map(|i| running.remove(i)).is_some()
    }

    fn write(&self, entry: &Entry) {
        let Some(path) = &self.file else { return };
        let Ok(mut line) = serde_json::to_string(entry) else {
            return;
        };
        line.push('\n');
        // One write call, so lines of several processes do not mix.
        let done = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = done {
            eprintln!("fake-llama-server: cannot write FAKE_LLAMA_LEDGER={path}: {e}");
        }
    }

    async fn tell_router(&self, event: &str, entry: &Entry) {
        if let Some((port, client)) = &self.router {
            let url = format!("http://127.0.0.1:{port}/fake/ledger/{event}");
            let _ = client.post(url).json(entry).send().await;
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}
