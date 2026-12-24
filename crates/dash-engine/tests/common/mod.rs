//! A llama-server for the tests: the fake one, or a real build named in REAL_LLAMA_SERVER with a model in REAL_MODEL.
#![allow(dead_code)]
use dash_engine::client::Client;
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        LazyLock,
        atomic::{AtomicU32, Ordering},
    },
    time::{Duration, Instant},
};

static FAKE: LazyLock<PathBuf> = LazyLock::new(|| {
    // Tests of one package do not build another package's program.
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let built = Command::new(cargo)
        .args(["build", "-q", "-p", "fake-llama"])
        .status();
    assert!(built.unwrap().success(), "fake-llama does not build");
    // Newer cargo keeps test programs deeper below the profile's folder than older cargo does.
    let name = format!("fake-llama-server{}", std::env::consts::EXE_SUFFIX);
    let test = std::env::current_exe().unwrap();
    test.ancestors()
        .skip(1)
        .map(|dir| dir.join(&name))
        .find(|exe| exe.is_file())
        .expect("the built fake server is in a folder above this test")
});

pub fn real() -> Option<(PathBuf, String)> {
    let exe = std::env::var("REAL_LLAMA_SERVER").ok()?;
    Some((
        exe.into(),
        std::env::var("REAL_MODEL").expect("REAL_MODEL names a .gguf file"),
    ))
}

pub fn fake_exe() -> PathBuf {
    FAKE.clone()
}

pub fn folder() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("dash-engine-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub struct Server {
    pub dir: PathBuf,
    pub client: Client,
    pub child: Child,
}

impl Server {
    /// A router with `a` (2 slots of 512), `b` (4 slots sharing 1024) and `c 3` (its file is missing).
    pub async fn start(config: &str) -> Self {
        let dir = folder();
        let model = dir.join("m.gguf").display().to_string();
        std::fs::write(&model, "x").unwrap();
        Self::run(dir, &fake_exe(), &model, config).await
    }

    pub async fn run(dir: PathBuf, exe: &std::path::Path, model: &str, config: &str) -> Self {
        std::fs::write(dir.join("config.json"), config).unwrap();
        let ini = format!(
            "version = 1\n\n[*]\nn-gpu-layers = 0\nthreads = 1\n\n[a]\nmodel = {model}\nc = 1024\nparallel = 2\n\n\
             [b]\nmodel = {model}\nc = 1024\n\n[c 3]\nmodel = {model}.missing\n"
        );
        std::fs::write(dir.join("models.ini"), ini).unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        std::fs::write(
            dir.join("log"),
            "===== dashboard start 2026-06-15 12:00:00 =====\n",
        )
        .unwrap();
        let log = std::fs::OpenOptions::new()
            .append(true)
            .open(dir.join("log"))
            .unwrap();
        let mut command = Command::new(exe);
        command
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &port.to_string(),
                "--metrics",
                "--models-preset",
            ])
            .arg(dir.join("models.ini"))
            .env("FAKE_LLAMA_CONFIG", dir.join("config.json"))
            .env("FAKE_LLAMA_LEDGER", dir.join("ledger"))
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log);
        if cfg!(unix) {
            command.env("LD_LIBRARY_PATH", exe.parent().unwrap());
        }
        let server = Server {
            client: Client::new(format!("http://127.0.0.1:{port}/")),
            child: command.spawn().unwrap(),
            dir,
        };
        until("the server answers", async || {
            server.client.alive(Duration::from_secs(1)).await
        })
        .await;
        server
    }

    pub async fn loaded(&self, id: &str) {
        self.client.load(id).await.unwrap();
        until("the model is loaded", async || {
            self.status(id).await.status == "loaded"
        })
        .await;
    }

    pub async fn status(&self, id: &str) -> dash_engine::client::RouterModel {
        let models = self.client.models().await.unwrap();
        models.into_iter().find(|m| m.id == id).unwrap()
    }

    pub fn log(&self) -> Vec<u8> {
        std::fs::read(self.dir.join("log")).unwrap()
    }

    pub fn ledger(&self) -> Vec<serde_json::Value> {
        let text = std::fs::read_to_string(self.dir.join("ledger")).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // Its model processes see their input close, and end too.
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub async fn until(what: &str, mut check: impl AsyncFnMut() -> bool) {
    let start = Instant::now();
    while !check().await {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "never happened: {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Gives something up to 5 s to come true, and leaves it to the caller to say what is wrong if it does not.
pub async fn settled(mut check: impl AsyncFnMut() -> bool) {
    let start = Instant::now();
    while !check().await && start.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Unix time of the start line in a log.
pub fn log_start(log: &[u8]) -> f64 {
    match dash_engine::log::LogParser::new(0).push(log).first() {
        Some(dash_engine::log::LogEvent::ServerStart { at }) => *at,
        other => panic!("no start line but {other:?}"),
    }
}
