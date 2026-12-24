//! Starts the real program on a free port in a folder of its own.
#![allow(dead_code)]
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    process::Stdio,
    sync::atomic::{AtomicU32, Ordering},
    time::{Duration, Instant},
};
use tokio::process::{Child, Command};

pub const EXE: &str = env!("CARGO_BIN_EXE_fake-llama-server");

pub struct Fake {
    pub dir: PathBuf,
    pub port: u16,
    pub child: Child,
    pub http: reqwest::Client,
}

pub fn temp_dir() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("fake-llama-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub fn free_port() -> u16 {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

impl Fake {
    /// Models `a` (512 tokens, 2 slots) and `b` (8192 tokens, its slots left to the server).
    pub async fn router(config: Value) -> Self {
        Self::router_with(config, &[]).await
    }

    pub async fn router_with(config: Value, extra: &[&str]) -> Self {
        let dir = temp_dir();
        std::fs::write(dir.join("m.gguf"), b"x").unwrap();
        let model = dir.join("m.gguf");
        let model = model.display();
        let ini = format!(
            "version = 1\n\n[*]\nn-gpu-layers = 99\n\n[a]\nmodel = {model}\nc = 1024\nparallel = 2\n\n[b]\nmodel = {model}\nctx-size = 8192\n"
        );
        let preset = dir.join("models.ini");
        std::fs::write(&preset, ini).unwrap();
        let preset = preset.display().to_string();
        let mut args = vec!["--models-preset", preset.as_str(), "--metrics"];
        args.extend(extra);
        Self::start(dir.clone(), config, &args).await
    }

    pub async fn start(dir: PathBuf, config: Value, args: &[&str]) -> Self {
        std::fs::write(dir.join("config.json"), config.to_string()).unwrap();
        let port = free_port();
        let log = std::fs::File::create(dir.join("log")).unwrap();
        let child = Command::new(EXE)
            .args(args)
            .args(["--port", &port.to_string()])
            .env("FAKE_LLAMA_CONFIG", dir.join("config.json"))
            .env("FAKE_LLAMA_LEDGER", dir.join("ledger"))
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        let fake = Fake {
            dir,
            port,
            child,
            http,
        };
        fake.until("the server answers", async || {
            matches!(fake.http.get(fake.url("/health")).send().await, Ok(r) if r.status() == 200)
        })
        .await;
        fake
    }

    pub fn config(&self, config: Value) {
        std::fs::write(self.dir.join("config.json"), config.to_string()).unwrap();
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        read(self.http.get(self.url(path)).send().await.unwrap()).await
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let sent = self.http.post(self.url(path)).json(&body).send().await;
        read(sent.unwrap()).await
    }

    pub async fn until(&self, what: &str, mut check: impl AsyncFnMut() -> bool) {
        let start = Instant::now();
        while !check().await {
            assert!(
                start.elapsed() < Duration::from_secs(20),
                "never happened: {what}\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("log")).unwrap_or_default()
    }

    pub async fn status(&self, id: &str) -> Value {
        let (_, list) = self.get("/models").await;
        let models = list["data"].as_array().unwrap().clone();
        let found = models.into_iter().find(|m| m["id"] == id);
        found.unwrap_or_else(|| panic!("no model {id}"))["status"].clone()
    }

    pub async fn load(&self, id: &str) {
        let (status, _) = self.post("/models/load", json!({"model": id})).await;
        assert_eq!(status, 200);
        self.until("the model is loaded", async || {
            self.status(id).await["value"] == "loaded"
        })
        .await;
    }

    pub async fn ledger(&self) -> Vec<Value> {
        let (_, all) = self.get("/fake/ledger").await;
        all.as_array().unwrap().clone()
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

async fn read(response: reqwest::Response) -> (u16, Value) {
    let status = response.status().as_u16();
    let text = response.text().await.unwrap_or_default();
    let body = serde_json::from_str(&text).unwrap_or(Value::String(text));
    (status, body)
}

pub fn words(n: usize) -> String {
    (0..n).map(|i| format!("w{i} ")).collect()
}
