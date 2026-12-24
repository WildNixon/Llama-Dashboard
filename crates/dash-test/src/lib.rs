//! Runs the real `llama-dash` in a folder of its own, against real fake-llama-server processes.
use dash_core::{App, Options, config::Config};
use dash_platform::{Look, Platform};
use serde_json::{Value, json};
use std::{
    hash::{BuildHasher, RandomState},
    net::{TcpListener, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

pub const A: &str = "model-a";
pub const B: &str = "model-b";
pub const C: &str = "model-c";

/// The fake server, built if it is missing or old. Cargo says where it put it.
pub fn fake() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let built = Command::new(cargo)
            .args(["build", "-q", "-p", "fake-llama", "--message-format=json"])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .stderr(Stdio::inherit())
            .output()
            .unwrap();
        assert!(built.status.success(), "fake-llama could not be built");
        let said = String::from_utf8_lossy(&built.stdout).into_owned();
        let messages = said
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok());
        let mut programs = messages.filter_map(|m| m["executable"].as_str().map(PathBuf::from));
        programs
            .find(|p| p.file_stem().is_some_and(|n| n == "fake-llama-server"))
            .expect("cargo names the fake server it built")
    })
}

/// The program under test. Cargo has built it before it runs a test of its package, into a folder above the test's own.
fn dash() -> PathBuf {
    let name = format!("llama-dash{}", std::env::consts::EXE_SUFFIX);
    let test = std::env::current_exe().unwrap();
    let mut above = test.ancestors().skip(1).map(|dir| dir.join(&name));
    above.find(|p| p.is_file()).expect("cargo built llama-dash")
}

/// A program in a test's `bin` folder.
pub fn program(name: &str) -> String {
    format!("bin/{name}{}", std::env::consts::EXE_SUFFIX)
}

/// A copy, not a link: Windows does not delete any name of a program that is running somewhere.
fn put_program(at: &Path) {
    if cfg!(windows) || std::fs::hard_link(fake(), at).is_err() {
        std::fs::copy(fake(), at).unwrap();
    }
}

/// A port below those that systems give out by themselves (from 32768 on Linux, 49152 on Windows). So a port that a test
/// only watches is not taken meanwhile by a model process of the test beside it.
pub fn free_port() -> u16 {
    const FIRST: u64 = 20_000;
    const MANY: u64 = 12_000;
    static NEXT: OnceLock<AtomicU64> = OnceLock::new();
    let next = NEXT.get_or_init(|| RandomState::new().hash_one(std::process::id()).into());
    loop {
        let n = next.fetch_add(1, Ordering::Relaxed);
        let port = u16::try_from(FIRST + n % MANY).unwrap();
        if TcpListener::bind(("127.0.0.1", port)).is_ok() {
            return port;
        }
    }
}

pub fn port_open(port: u16) -> bool {
    // With a limit, because Windows tries a closed port for two seconds.
    TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

fn system() -> &'static dyn Platform {
    static SYSTEM: OnceLock<Arc<dyn Platform>> = OnceLock::new();
    &**SYSTEM.get_or_init(dash_platform::native)
}

pub fn alive(pid: u64) -> bool {
    matches!(system().process(pid as u32), Look::There(_))
}

/// Ends one process at once, as a crash does.
fn end(pid: u32, tree: bool) {
    if let Look::There(p) = system().process(pid) {
        system().kill(p.id(), tree);
    }
}

pub fn kill(pid: u64) {
    end(pid as u32, false);
}

pub struct Dash {
    pub dir: tempfile::TempDir,
    pub port: u16,
    pub router: u16,
    pub watched: [u16; 2],
    pub child: Option<Child>,
    pub others: Vec<Child>,
    pub http: reqwest::Client,
}

const SETTINGS: &str = "FAKE_LLAMA_CONFIG";

/// For a test with the dashboard inside it. The fake server then takes its settings from this process's environment,
/// so the test starts itself again with that set.
pub fn in_own_process(test: &str, body: impl Future<Output = ()>) {
    if std::env::var_os(SETTINGS).is_some() {
        return tokio::runtime::Runtime::new().unwrap().block_on(body);
    }
    let dir = tempfile::tempdir().unwrap();
    let again = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env(SETTINGS, dir.path().join("fake.json"))
        .status();
    assert!(again.unwrap().success());
}

/// Changes how the fake server of such a test behaves.
pub fn fake_here(c: Value) {
    std::fs::write(std::env::var_os(SETTINGS).unwrap(), c.to_string()).unwrap();
}

impl Drop for Dash {
    fn drop(&mut self) {
        for c in self.child.iter_mut().chain(&mut self.others) {
            let _ = c.kill();
            let _ = c.wait();
        }
        // The dashboard keeps the pid of the server it left running here, and takes the file away when it stops one.
        let left = std::fs::read_to_string(self.path("logs/router.pid"));
        if let Some(pid) = left.ok().and_then(|t| t.trim().parse().ok()) {
            end(pid, true);
        }
    }
}

impl Dash {
    /// A folder like the user's, and the dashboard running in it. `more` is added to config.json.
    pub async fn new(more: Value) -> Self {
        let mut d = Self::folder(more);
        d.launch().await;
        d
    }

    /// Runs the dashboard inside the test, where its options can be set.
    pub async fn inside(&self, set: impl FnOnce(&mut Options), system: Arc<dyn Platform>) {
        let (cfg, _) = Config::load(&self.path("config.json"));
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", self.port))
            .await
            .unwrap();
        let mut options = Options::new(self.dir.path());
        set(&mut options);
        let app = App::boot(options, cfg, vec![], system).await.unwrap();
        tokio::spawn(dash_server::serve(app, listener));
    }

    pub fn folder(more: Value) -> Self {
        let dir = tempfile::Builder::new()
            .prefix("dash-test-")
            .tempdir()
            .unwrap();
        let root = dir.path();
        for sub in ["models", "bin", "projects"] {
            std::fs::create_dir(root.join(sub)).unwrap();
        }
        for name in ["fake-llama-server", "llama-fit-params"] {
            put_program(&root.join(program(name)));
        }
        let mut ini = String::from(
            "version = 1\n\n; keep this comment\n[*]\nn-gpu-layers = 99\nc = 8192\n\n",
        );
        for id in [A, B, C] {
            let path = root.join("models").join(format!("{id}.gguf"));
            std::fs::write(&path, vec![0u8; 1 << 20]).unwrap();
            ini += &format!("[{id}]\nmodel = {}\n", path.display());
            if id == C {
                ini += &format!("mmproj = {}\n", root.join("models/mmproj-x.gguf").display());
            }
            ini += "\n";
        }
        std::fs::write(root.join("models/mmproj-x.gguf"), "x").unwrap();
        ini += &format!(
            "[missing-model]\nmodel = {}\n",
            root.join("models/does-not-exist.gguf").display()
        );
        std::fs::write(root.join("models.ini"), ini).unwrap();

        let (port, router) = (free_port(), free_port());
        let watched = [free_port(), free_port()];
        let mut cfg = json!({
            "server_exe": root.join(program("fake-llama-server")), "models_dir": root.join("models"),
            "host": "127.0.0.1", "router_port": router, "dashboard_port": port, "models_max": 2,
            "default_ctx": 8192, "default_gpu_layers": 99, "extra_args": [], "watch_ports": watched,
            "watch_names": {watched[0].to_string(): "sim", watched[1].to_string(): "other"},
        });
        for (k, v) in more.as_object().unwrap() {
            cfg[k] = v.clone();
        }
        let d = Self {
            dir,
            port,
            router,
            watched,
            child: None,
            others: vec![],
            http: reqwest::Client::builder()
                .no_proxy()
                .pool_max_idle_per_host(0)
                .build()
                .unwrap(),
        };
        d.write("config.json", &cfg.to_string());
        d.write(
            "profiles.json",
            &json!({
                "small": {"description": "two small models", "refuse_if_shiro_running": true,
                    "models": [{"id": A, "role": "writer", "ctx": 4096, "slots": 1},
                               {"id": B, "role": "grader", "ctx": 6144, "slots": 2}]},
                "small2": {"description": "other settings",
                    "models": [{"id": A, "ctx": 8192, "slots": 1}, {"id": C, "ctx": 4096, "slots": 1}]},
                "bad": {"models": [{"id": "no-such-model"}]},
                "broken": {"models": [{"id": A}, {"id": "missing-model"}]},
            })
            .to_string(),
        );
        d.fake(json!({}));
        d
    }

    /// Changes how the fake server behaves, at once.
    pub fn fake(&self, mut c: Value) {
        for (k, v) in [("load_ms", json!(50)), ("gen_tps", json!(400))] {
            if c.get(k).is_none() {
                c[k] = v;
            }
        }
        self.write("fake.json", &c.to_string());
    }

    /// A project with one profile `p` of model A as `writer`.
    pub fn project(&self, id: &str, top: &str, profile: &str) {
        self.write(
            &format!("projects/{id}.toml"),
            &format!(
                "name = \"{id}\"\n{top}\n\n[profile.p]\n{profile}\nmodels = [{{ role = \"writer\", id = \"{A}\", ctx = 4096, slots = 1 }}]\n"
            ),
        );
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    /// Renamed into place, so nobody reads half a file.
    pub fn write(&self, name: &str, text: &str) {
        let tmp = self.path(&format!("{name}.new"));
        std::fs::write(&tmp, text).unwrap();
        // Windows refuses while someone is just reading the old one.
        let begun = Instant::now();
        while let Err(e) = std::fs::rename(&tmp, self.path(name)) {
            assert!(begun.elapsed() < Duration::from_secs(3), "{name}: {e}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Something done to the dashboard's own database, behind its back.
    pub fn sql(&self, what: &str) {
        let db = rusqlite::Connection::open(self.path("dash.db")).unwrap();
        db.busy_timeout(Duration::from_secs(5)).unwrap();
        db.execute_batch(what).unwrap();
    }

    pub fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(name)).unwrap()
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut c = Command::new(dash());
        c.args(["--dir", &self.dir.path().display().to_string()])
            .args(args)
            .env("FAKE_LLAMA_CONFIG", self.path("fake.json"))
            .env("FAKE_LLAMA_LEDGER", self.path("ledger"))
            .stdin(Stdio::null());
        c
    }

    pub async fn launch(&mut self) {
        self.launch_with("NOTHING_MORE", "").await;
    }

    /// With one more environment variable.
    pub async fn launch_with(&mut self, name: &str, value: impl AsRef<std::ffi::OsStr>) {
        let out = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.path("out"))
            .unwrap();
        self.child = Some(
            self.command(&[])
                .env(name, value)
                .stdout(out.try_clone().unwrap())
                .stderr(out)
                .spawn()
                .unwrap(),
        );
        let begun = Instant::now();
        while !matches!(self.http.get(self.url("/api/state")).send().await, Ok(r) if r.status() == 200)
        {
            assert!(
                begun.elapsed() < Duration::from_secs(20),
                "no dashboard: {}",
                self.read("out")
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    /// As when the window is closed or the program dies: no chance to tidy up.
    pub fn kill_dashboard(&mut self) {
        if let Some(mut c) = self.child.take() {
            c.kill().unwrap();
            c.wait().unwrap();
        }
    }

    pub async fn relaunch(&mut self) {
        self.kill_dashboard();
        self.launch().await;
    }

    /// A llama-server of another program, on a watched port.
    pub async fn other_server(&mut self, port: u16) -> u64 {
        let c = Command::new(self.path(&program("fake-llama-server")))
            .args([
                "-m",
                &self.path("models/model-b.gguf").display().to_string(),
            ])
            .args(["--port", &port.to_string(), "-c", "4096", "--metrics"])
            .env("FAKE_LLAMA_CONFIG", self.path("fake.json"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let pid = u64::from(c.id());
        self.others.push(c);
        self.until("the other server is up", 10, async || port_open(port))
            .await;
        pid
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    pub async fn get(&self, path: &str) -> (u16, Value) {
        let r = self.http.get(self.url(path)).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    pub async fn ok(&self, path: &str) -> Value {
        let (status, v) = self.get(path).await;
        assert_eq!(status, 200, "GET {path}: {v}");
        v
    }

    pub async fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let r = self
            .http
            .post(self.url(path))
            .header("X-Llama-Dash", "1")
            .json(&body)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    /// A POST that has to succeed.
    pub async fn act(&self, path: &str, body: Value) -> Value {
        let (status, v) = self.post(path, body.clone()).await;
        assert!(
            status == 200 && v["ok"] == true,
            "POST {path} {body}: {status} {v}\n{}",
            self.end_of_log()
        );
        v
    }

    /// A POST that has to fail with this in its error.
    pub async fn fails(&self, path: &str, body: Value, want: &str) -> Value {
        let (status, v) = self.post(path, body.clone()).await;
        let error = v["error"].as_str().unwrap_or_default();
        assert!(
            status == 200 && v["ok"] == false && error.contains(want),
            "POST {path} {body}: {status} {v}"
        );
        v
    }

    pub fn end_of_log(&self) -> String {
        let text = std::fs::read_to_string(self.path("logs/launcher.log")).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        lines[lines.len().saturating_sub(15)..].join("\n")
    }

    pub async fn state(&self) -> Value {
        self.ok("/api/state").await
    }

    pub async fn model(&self, id: &str) -> Value {
        find(&self.state().await["models"], "id", id)
    }

    pub async fn until(&self, what: &str, seconds: u64, mut done: impl AsyncFnMut() -> bool) {
        let begun = Instant::now();
        while !done().await {
            if begun.elapsed() > Duration::from_secs(seconds) {
                panic!("not within {seconds} s: {what}\n{}", self.end_of_log());
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    /// Waits until the state fits, and returns it.
    pub async fn state_where(
        &self,
        what: &str,
        seconds: u64,
        fits: impl Fn(&Value) -> bool,
    ) -> Value {
        let begun = Instant::now();
        loop {
            let s = self.state().await;
            if fits(&s) {
                return s;
            }
            if begun.elapsed() > Duration::from_secs(seconds) {
                let short = json!({"server": s["server"], "lease": s["lease"], "run": s["run"], "notices": s["notices"],
                    "calls": s["calls"], "bench": s["bench"], "profile": s["profile"]["active"]});
                panic!(
                    "not within {seconds} s: {what}\n{short:#}\n{}",
                    self.end_of_log()
                );
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    pub async fn until_status(&self, id: &str, status: &str) {
        self.until(&format!("{id} is {status}"), 20, async || {
            self.model(id).await["status"] == status
        })
        .await;
    }

    pub async fn load(&self, id: &str) {
        self.act("/api/models/load", json!({"model": id})).await;
        self.until_status(id, "loaded").await;
    }

    pub fn router_url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.router)
    }

    /// A prompt of `words` words that shares nothing with other prompts, answered with exactly `n` tokens.
    pub async fn generate(&self, model: &str, words: usize, n: u64) -> (u16, Value) {
        static COUNT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let k = COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let prompt: Vec<String> = (0..words).map(|i| format!("w{k}x{i}")).collect();
        let body =
            json!({"model": model, "prompt": prompt.join(" "), "n_predict": n, "ignore_eos": true});
        let r = self
            .http
            .post(self.router_url("/completion"))
            .json(&body)
            .send()
            .await
            .unwrap();
        (r.status().as_u16(), r.json().await.unwrap_or(Value::Null))
    }

    pub async fn slots(&self, model: &str) -> Vec<u64> {
        let url = self.router_url(&format!("/slots?model={model}&autoload=false"));
        let v: Value = self
            .http
            .get(url)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        v.as_array()
            .unwrap()
            .iter()
            .map(|s| s["n_ctx"].as_u64().unwrap())
            .collect()
    }

    /// Everything the fake servers say they did.
    pub fn ledger(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.path("ledger")).unwrap_or_default();
        text.lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    pub async fn calls(&self) -> Vec<Value> {
        self.ok("/api/calls?n=5000").await["calls"]
            .as_array()
            .unwrap()
            .clone()
    }

    /// Asks for profile `p` of a project and waits until the lease is active.
    pub async fn leased(&self, project: &str, more: Value) -> String {
        let id = self.ask(project, more).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        self.lease_is(&id, "active").await;
        id
    }

    pub async fn ask(&self, project: &str, more: Value) -> Value {
        let mut body = json!({"project": project, "profile": "p"});
        for (k, v) in more.as_object().unwrap() {
            body[k] = v.clone();
        }
        self.act("/api/lease", body).await["lease"].clone()
    }

    pub async fn lease(&self, id: &str) -> Value {
        self.ok(&format!("/api/lease?id={id}")).await["lease"].clone()
    }

    pub async fn lease_is(&self, id: &str, status: &str) -> Value {
        let begun = Instant::now();
        loop {
            let l = self.lease(id).await;
            if l["status"] == status {
                return l;
            }
            assert!(
                begun.elapsed() < Duration::from_secs(25),
                "lease is not {status}: {l}\n{}",
                self.end_of_log()
            );
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    }

    pub async fn pid(&self) -> u64 {
        self.state().await["server"]["pid"]
            .as_u64()
            .expect("a running server")
    }
}

/// The entry of a list whose field has this value; null when there is none.
pub fn find(list: &Value, key: &str, is: &str) -> Value {
    list.as_array()
        .into_iter()
        .flatten()
        .find(|m| m[key] == is)
        .cloned()
        .unwrap_or(Value::Null)
}
