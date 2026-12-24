//! A llama-server that runs for one test.
use crate::common::{fake_exe, folder};
use dash_engine::client::Client;
use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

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
            server.client.models().await.is_ok()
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
