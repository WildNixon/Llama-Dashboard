//! The router: starts this program again for each loaded model and passes requests on.
use crate::{
    args::{self, Options},
    config::{Build, Config},
    ledger::{Entry, Ledger},
    log, model, pause,
    reply::{self, TASK_HEADER},
};
use anyhow::{Context, Result};
use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{Path, State},
    http::{HeaderValue, Method, Uri, header},
    response::Response,
    routing::{get, post},
};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    process::Stdio,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{Child, Command},
    sync::{mpsc, watch},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Status {
    Unloaded,
    Loading,
    Loaded,
}

struct Instance {
    options: Options,
    status: Status,
    /// None before the first load.
    exit_code: Option<i32>,
    port: u16,
    last_used: Instant,
    info: Value,
    /// Tells the task that owns the process to stop it.
    stop: Option<mpsc::UnboundedSender<()>>,
}

impl Instance {
    fn new(options: Options) -> Self {
        Instance {
            options,
            status: Status::Unloaded,
            exit_code: None,
            port: 0,
            last_used: Instant::now(),
            info: Value::Null,
            stop: None,
        }
    }

    fn n_ctx(&self) -> u64 {
        let ctx = args::number(&self.options, "ctx-size").filter(|n| *n > 0);
        let slots = args::number(&self.options, "parallel").filter(|n| *n > 0);
        (ctx.unwrap_or(8192) / slots.unwrap_or(1)) as u64
    }
}

impl Instance {
    /// As the router of b13681 measures it, on a made-up card: the same sums as `llama-fit-params`.
    fn memory(&self) -> Value {
        let path = args::text(&self.options, "model").unwrap_or_default();
        let model = std::fs::metadata(path).map_or(0, |f| f.len());
        let ctx = args::number(&self.options, "ctx-size")
            .filter(|n| *n > 0)
            .unwrap_or(8192) as u64;
        let part = json!({"n_ctx": ctx, "devices": [
            {"kind": "device", "name": "CUDA0", "model": model, "context": ctx * 32768, "compute": 100u64 << 20},
            {"kind": "host", "name": "Host", "model": 0, "context": 0, "compute": 0},
        ]});
        let loaded = self.status == Status::Loaded;
        json!({"status": "measured", "min": part, "max": part, "effective": loaded.then(|| part.clone())})
    }
}

struct Server {
    exe: String,
    options: Options,
    preset: Option<String>,
    port: u16,
    models_max: usize,
    autoload: bool,
    instances: Mutex<BTreeMap<String, Instance>>,
    changed: watch::Sender<u64>,
    ledger: Ledger,
    finished: AtomicU64,
    client: reqwest::Client,
}

type App = State<Arc<Server>>;

pub async fn run(options: &Options) -> i32 {
    let config = Config::read();
    let old = config.build == Build::B9524;
    let host = args::text(options, "host").unwrap_or("127.0.0.1");
    let port = args::number(options, "port").unwrap_or(8080) as u16;
    let exe = match std::env::current_exe() {
        Ok(path) => path.to_string_lossy().into_owned(),
        Err(e) => {
            eprintln!("fake-llama-server: cannot find its own path: {e}");
            return 1;
        }
    };
    if old {
        log::line(
            'I',
            "log_info: verbosity = 3 (adjust with the `-lv N` CLI arg)",
        );
        log::srv('I', "init", "running without SSL");
        log::srv('I', "init", "using 8 threads for HTTP server");
    } else {
        log::srv('I', "llama_server", "initializing ...");
        log::srv(
            'I',
            "server_run_r",
            "starting server in router mode. models will be automatically loaded on-demand",
        );
    }
    let server = Arc::new(Server {
        exe,
        options: options.clone(),
        preset: args::text(options, "models-preset").map(String::from),
        port,
        models_max: args::number(options, "models-max").unwrap_or(4).max(0) as usize,
        autoload: !options.contains_key("no-models-autoload"),
        instances: Mutex::default(),
        changed: watch::Sender::new(0),
        ledger: Ledger::new(None),
        finished: AtomicU64::new(0),
        client: reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap_or_default(),
    });
    if let Err(e) = server.read_preset(old) {
        log::srv(
            'E',
            "llama_server",
            &format!("failed to initialize router models: {e:#}"),
        );
        return 1;
    }
    if old {
        log::srv(
            'I',
            "llama_server",
            "starting router server, no model will be loaded in this process",
        );
        log::srv('I', "start", "binding port with default address family");
    }
    pause(config.slow_start_ms).await;
    let listener = match crate::bind(host, port, config.build, true).await {
        Ok(listener) => listener,
        Err(code) => return code,
    };
    if old {
        let text = format!("router server is listening on http://{host}:{port}");
        log::srv('I', "llama_server", &text);
        log::srv('W', "llama_server", "NOTE: router mode is experimental");
    } else {
        let text = format!("listening on http://localhost:{port}");
        log::srv('I', "server_on_li", &text);
    }
    let serving = tokio::spawn(crate::serve(listener, routes(server.clone())));
    crate::stop_signal().await;
    log::srv('I', "operator()", "operator(): cleaning up before exit...");
    server.stop_all().await;
    serving.abort();
    0
}

fn routes(server: Arc<Server>) -> Router {
    Router::new()
        .route(
            "/health",
            get(async || reply::json(200, -1, json!({"status": "ok"}))),
        )
        .route("/models", get(models))
        .route("/v1/models", get(models))
        .route("/models/load", post(load))
        .route("/models/unload", post(unload))
        .route("/fake/ledger", get(ledger))
        .route("/fake/ledger/{event}", post(from_child))
        .fallback(forward)
        .with_state(server)
}

impl Server {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Instance>> {
        self.instances.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Reads the preset file. Returns the running models whose settings changed or that are gone from it.
    fn read_preset(&self, old: bool) -> Result<Vec<String>> {
        let mut wanted = match &self.preset {
            Some(path) => args::read_preset(path, &self.options)?,
            None => BTreeMap::new(),
        };
        if !old {
            wanted.remove("default");
        }
        let count = wanted.len();
        if old {
            log::srv('I', "load_models", "Loaded 0 cached model presets");
            let from = self.preset.as_deref().unwrap_or("nothing");
            let text = format!("Loaded {count} custom model presets from {from}");
            log::srv('I', "load_models", &text);
            let text = format!("Available models ({count}) (*: custom preset)");
            log::srv('I', "operator()", &text);
        } else {
            log::srv('I', "operator()", &format!("Available models ({count}):"));
        }
        for name in wanted.keys() {
            let text = if old {
                format!("  * {name}")
            } else {
                format!("  [    preset] {name}")
            };
            log::srv('I', "operator()", &text);
        }
        let mut instances = self.lock();
        let mut stale = Vec::new();
        instances.retain(|name, instance| {
            if instance.status == Status::Unloaded {
                return wanted.contains_key(name);
            }
            if wanted.get(name) != Some(&instance.options) {
                stale.push(name.clone());
            }
            true
        });
        for (name, options) in wanted {
            match instances.get_mut(&name) {
                Some(instance) => instance.options = options,
                None => {
                    instances.insert(name, Instance::new(options));
                }
            }
        }
        Ok(stale)
    }

    fn list(&self) -> Value {
        let build = Config::read().build;
        let data: Vec<Value> = self
            .lock()
            .iter()
            .map(|(id, m)| {
                let value = match m.status {
                    Status::Unloaded => "unloaded",
                    Status::Loading => "loading",
                    Status::Loaded => "loaded",
                };
                let mut status = json!({
                    "value": value,
                    "args": args::child_args(&self.exe, id, m.port, &m.options),
                    "preset": args::preset_text(id, &m.options),
                });
                if let Some(code) = m
                    .exit_code
                    .filter(|c| *c != 0 && m.status == Status::Unloaded)
                {
                    status["exit_code"] = json!(code);
                    status["failed"] = json!(true);
                }
                let mut inputs = vec!["text"];
                if m.options.contains_key("mmproj") {
                    inputs.push("image");
                }
                let mut out = json!({
                    "id": id, "aliases": [], "tags": [], "object": "model", "owned_by": "llamacpp",
                    "created": log::unix_now() as u64, "status": status,
                    "architecture": {"input_modalities": inputs, "output_modalities": ["text"]},
                });
                if build == Build::B9524 {
                    out["need_download"] = json!(false);
                } else {
                    out["source"] = json!("preset");
                    out["can_remove"] = json!(false);
                    out["context_length"] = json!(m.n_ctx());
                    if args::number(&self.options, "models-memory-margin").is_some_and(|n| n > 0) {
                        out["memory"] = m.memory();
                    }
                }
                if m.status == Status::Loaded {
                    out["meta"] = m.info["meta"].clone();
                }
                out
            })
            .collect();
        json!({"data": data, "object": "list"})
    }

    /// Waits until `ready` holds for a model. Gives up when the model is gone.
    async fn wait_for(&self, id: &str, ready: impl Fn(&Instance) -> bool) {
        let mut changes = self.changed.subscribe();
        loop {
            changes.borrow_and_update();
            if self.lock().get(id).is_none_or(&ready) {
                return;
            }
            let _ = changes.changed().await;
        }
    }

    /// Starts loading. Returns at once, or after the least recently used model is out when the limit is reached.
    async fn load(self: &Arc<Self>, id: &str) -> Result<()> {
        loop {
            let oldest = {
                let instances = self.lock();
                let running = || {
                    instances
                        .iter()
                        .filter(|(_, m)| m.status != Status::Unloaded)
                };
                if self.models_max == 0 || running().count() < self.models_max {
                    None
                } else {
                    running()
                        .min_by_key(|(_, m)| m.last_used)
                        .map(|(name, _)| name.clone())
                }
            };
            let Some(oldest) = oldest else { break };
            let text = format!("models_max limit reached, removing LRU name={oldest}");
            log::srv('I', "unload_lru", &text);
            self.unload(&oldest);
            self.wait_for(&oldest, |m| m.status == Status::Unloaded)
                .await;
        }
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .context("failed to get a port number")?
            .port();
        let (stop, stopped) = mpsc::unbounded_channel();
        let child = {
            let mut instances = self.lock();
            let Some(instance) = instances.get_mut(id) else {
                anyhow::bail!("model name={id} is not found");
            };
            if instance.status != Status::Unloaded {
                return Ok(());
            }
            let text = format!("spawning server instance with name={id} on port {port}");
            log::srv('I', "load", &text);
            log::srv('I', "load", "spawning server instance with args:");
            let args = args::child_args(&self.exe, id, port, &instance.options);
            for arg in &args {
                log::srv('I', "load", &format!("  {arg}"));
            }
            let mut command = Command::new(&self.exe);
            command
                .args(&args[1..])
                .env(model::ROUTER_PORT, self.port.to_string())
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .kill_on_drop(true);
            let child = command.spawn().context("failed to spawn server instance")?;
            instance.status = Status::Loading;
            instance.port = port;
            instance.last_used = Instant::now();
            instance.stop = Some(stop);
            child
        };
        self.notify();
        tokio::spawn(
            self.clone()
                .look_after(id.to_string(), port, child, stopped),
        );
        Ok(())
    }

    /// Owns one child: copies its output to the log, stops it when told, and notes how it ended.
    async fn look_after(
        self: Arc<Self>,
        id: String,
        port: u16,
        mut child: Child,
        mut stopped: mpsc::UnboundedReceiver<()>,
    ) {
        let mut stdin = child.stdin.take();
        let output = child.stdout.take();
        let copying = async {
            let Some(output) = output else { return };
            let mut lines = BufReader::new(output).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let note = self.note_from_child(&id, &line);
                if !note || Config::read().build == Build::B9524 {
                    log::raw(&format!("[{port:>5}] {line}"));
                }
            }
        };
        let stopping = async {
            if stopped.recv().await.is_none() {
                std::future::pending::<()>().await;
            }
            let loading = self
                .lock()
                .get(&id)
                .is_some_and(|m| m.status == Status::Loading);
            if loading {
                log::srv(
                    'W',
                    "unload",
                    &format!("model name={id} is still loading, force-killing"),
                );
                return;
            }
            log::srv(
                'I',
                "operator()",
                &format!("stopping model instance name={id}"),
            );
            if let Some(stdin) = &mut stdin {
                let _ = stdin
                    .write_all(format!("{}\n", model::EXIT).as_bytes())
                    .await;
                let _ = stdin.flush().await;
            }
            pause(10_000).await;
            let text = format!("force-killing model instance name={id} after 10 seconds timeout");
            log::srv('W', "operator()", &text);
        };
        let asked = tokio::select! {
            () = copying => false,
            () = stopping => {
                let _ = child.start_kill();
                true
            }
        };
        let code = match child.wait().await {
            // A signal has no code; the shell's 128 + 9 says as much.
            Ok(status) => status.code().unwrap_or(137),
            Err(_) => 1,
        };
        self.ledger.child_died(port);
        if !asked && self.dies_unseen(&id) {
            // A fault of the real b9524: the router keeps saying `loading` until told to unload.
            let _ = stopped.recv().await;
            self.finish(&id, 0);
            return;
        }
        self.finish(&id, code);
        let text = format!("instance name={id} exited with status {code}");
        let who = if Config::read().build == Build::B9524 {
            "operator()"
        } else {
            "run"
        };
        log::srv('I', who, &text);
    }

    fn dies_unseen(&self, id: &str) -> bool {
        Config::read().die_load.iter().any(|m| m == id)
            && self
                .lock()
                .get(id)
                .is_some_and(|m| m.status == Status::Loading)
    }

    fn finish(&self, id: &str, code: i32) {
        if let Some(instance) = self.lock().get_mut(id) {
            instance.status = Status::Unloaded;
            instance.exit_code = Some(code);
            instance.stop = None;
        }
        self.notify();
    }

    /// True when the line was a message for the router.
    fn note_from_child(&self, id: &str, line: &str) -> bool {
        let mut instances = self.lock();
        let Some(instance) = instances.get_mut(id) else {
            return false;
        };
        if line.starts_with(model::READY) {
            instance.status = Status::Loaded;
        } else if let Some(info) = line.strip_prefix(model::INFO) {
            instance.info = serde_json::from_str(info).unwrap_or(Value::Null);
        } else {
            return false;
        }
        drop(instances);
        self.notify();
        true
    }

    /// False when the model is not running.
    fn unload(&self, id: &str) -> bool {
        let instances = self.lock();
        let Some(m) = instances.get(id).filter(|m| m.status != Status::Unloaded) else {
            return false;
        };
        log::srv('I', "unload", &format!("stopping model instance name={id}"));
        m.stop.as_ref().is_some_and(|stop| stop.send(()).is_ok())
    }

    async fn stop_all(&self) {
        let running: Vec<String> = self.lock().keys().cloned().collect();
        let running: Vec<String> = running.into_iter().filter(|id| self.unload(id)).collect();
        for id in running {
            self.wait_for(&id, |m| m.status == Status::Unloaded).await;
        }
    }

    /// The port of the model a request names, loading it first when the request allows that.
    async fn port_for(self: &Arc<Self>, id: &str, autoload: bool) -> Result<u16, Response> {
        let status = match self.lock().get_mut(id) {
            None => return Err(reply::invalid(&format!("model '{id}' not found"))),
            Some(m) => {
                if autoload {
                    m.last_used = Instant::now();
                }
                if m.status == Status::Loaded || (!autoload && m.status == Status::Loading) {
                    return Ok(m.port);
                }
                m.status
            }
        };
        if !autoload {
            return Err(reply::invalid("model is not loaded"));
        }
        let failed = |text: String| reply::error(500, -1, "server_error", &text);
        if status == Status::Unloaded {
            log::srv(
                'I',
                "ensure_model",
                &format!("model name={id} is not loaded, loading..."),
            );
            self.load(id).await.map_err(|e| failed(format!("{e:#}")))?;
        }
        let text = format!("waiting until model name={id} is fully loaded...");
        log::srv('I', "ensure_model", &text);
        self.wait_for(id, |m| m.status != Status::Loading).await;
        match self.lock().get(id) {
            Some(m) if m.status == Status::Loaded => Ok(m.port),
            _ => Err(failed(format!("model name={id} failed to load"))),
        }
    }
}

async fn models(State(server): App, uri: Uri) -> Response {
    if query(&uri, "reload").is_some() {
        match server.read_preset(Config::read().build == Build::B9524) {
            Err(e) => return reply::error(500, -1, "server_error", &format!("{e:#}")),
            Ok(stale) => {
                for id in stale {
                    let text =
                        format!("(reload) unloading model name={id} (source updated or removed)");
                    log::srv('I', "load_models", &text);
                    server.unload(&id);
                    server.wait_for(&id, |m| m.status == Status::Unloaded).await;
                }
                // Once more, for those that were gone from the file but still running.
                let _ = server.read_preset(Config::read().build == Build::B9524);
            }
        }
    }
    reply::json(200, -1, server.list())
}

fn model_of(body: &Bytes) -> Option<String> {
    let body: Value = serde_json::from_slice(body).ok()?;
    Some(body.get("model")?.as_str()?.to_string())
}

async fn load(State(server): App, body: Bytes) -> Response {
    let Some(id) = model_of(&body) else {
        return reply::invalid("model name is missing from the request");
    };
    match server.lock().get(&id).map(|m| m.status) {
        None => return reply::not_found(),
        Some(Status::Unloaded) => {}
        Some(_) => return reply::invalid("model is already running"),
    }
    match server.load(&id).await {
        Ok(()) => reply::json(200, -1, json!({"success": true})),
        Err(e) => reply::error(500, -1, "server_error", &format!("{e:#}")),
    }
}

async fn unload(State(server): App, body: Bytes) -> Response {
    let Some(id) = model_of(&body) else {
        return reply::invalid("model name is missing from the request");
    };
    if !server.lock().contains_key(&id) {
        return reply::not_found();
    }
    if server.unload(&id) {
        reply::json(200, -1, json!({"success": true}))
    } else {
        reply::invalid("model is not running")
    }
}

async fn ledger(State(server): App) -> Response {
    reply::json(200, -1, json!(server.ledger.all()))
}

async fn from_child(
    State(server): App,
    Path(event): Path<String>,
    Json(entry): Json<Entry>,
) -> Response {
    let ended = event == "ended";
    server.ledger.note_child(&event, entry);
    let limit = Config::read().crash_after_calls;
    if ended && server.finished.fetch_add(1, Ordering::Relaxed) + 1 == limit {
        tokio::spawn(async {
            // Long enough for the last answer to reach its client.
            pause(100).await;
            std::process::exit(1);
        });
    }
    reply::json(200, -1, json!({"ok": true}))
}

fn query(uri: &Uri, name: &str) -> Option<String> {
    let query = uri.query()?;
    query.split('&').find_map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (key == name).then(|| percent_decode(value))
    })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(byte) => {
                out.push(byte);
                i += 3;
            }
            None => {
                out.push(if bytes[i] == b'+' { b' ' } else { bytes[i] });
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Says so in the log when the client leaves before the answer is complete.
struct Watch {
    complete: bool,
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.complete {
            let text = match Config::read().build {
                Build::B9524 => "http client error: Connection handling canceled",
                Build::B13681 => "http client error: Failed to read connection",
            };
            log::srv('E', "operator()", text);
        }
    }
}

/// Everything that belongs to one model goes to its process, unchanged.
async fn forward(State(server): App, method: Method, uri: Uri, body: Bytes) -> Response {
    const FOR_MODELS: &[&str] = &[
        "/slots",
        "/metrics",
        "/props",
        "/completion",
        "/completions",
        "/v1/completions",
        "/v1/chat/completions",
        "/chat/completions",
    ];
    let path = uri.path();
    if !FOR_MODELS.contains(&path) {
        return reply::not_found();
    }
    let id = if method == Method::POST {
        model_of(&body)
    } else {
        query(&uri, "model")
    };
    let Some(id) = id else {
        if path == "/props" {
            return router_props(&server);
        }
        return reply::invalid("model name is missing from the request");
    };
    let autoload = match query(&uri, "autoload") {
        Some(v) => !matches!(v.as_str(), "false" | "0"),
        None => server.autoload,
    };
    let port = match server.port_for(&id, autoload).await {
        Ok(port) => port,
        Err(response) => return response,
    };
    if Config::read().build == Build::B9524 {
        let text = format!("proxying request to model {id} on port {port}");
        log::srv('I', "proxy_reques", &text);
    }
    let url = format!(
        "http://127.0.0.1:{port}{}",
        uri.path_and_query().map_or("/", |p| p.as_str())
    );
    let mut watch = Watch { complete: false };
    let sent = server
        .client
        .request(method, url)
        .header(header::CONTENT_TYPE, "application/json")
        .timeout(Duration::from_secs(3600))
        .body(body)
        .send()
        .await;
    let answer = match sent {
        Ok(answer) => answer,
        Err(e) => {
            watch.complete = true;
            let text = if e.is_connect() {
                "proxy error: Could not establish connection"
            } else {
                "proxy error: Failed to read connection"
            };
            return reply::with_type(500, -1, "text/plain", text);
        }
    };
    let mut response = Response::builder().status(answer.status());
    for name in [
        header::CONTENT_TYPE,
        header::SERVER,
        header::HeaderName::from_static(TASK_HEADER),
    ] {
        if let Some(value) = answer.headers().get(&name) {
            response = response.header(name, HeaderValue::from(value));
        }
    }
    // `watch` lives in the stream: dropped with it when the client leaves, complete when it ends by itself.
    let pieces = Box::pin(answer.bytes_stream());
    let stream = futures_util::stream::unfold(Some((pieces, watch)), async |state| {
        let (mut pieces, mut watch) = state?;
        match pieces.next().await {
            Some(Ok(piece)) => Some((Ok(piece), Some((pieces, watch)))),
            Some(Err(e)) => {
                watch.complete = true;
                Some((Err(e), None))
            }
            None => {
                watch.complete = true;
                None
            }
        }
    });
    response
        .body(Body::from_stream(stream))
        .unwrap_or_else(|_| reply::error(500, -1, "server_error", "proxy error"))
}

fn router_props(server: &Server) -> Response {
    let body = json!({
        "role": "router",
        "max_instances": server.models_max,
        "models_autoload": server.autoload,
        "model_alias": "llama-server",
        "model_path": "none",
        "default_generation_settings": {"params": null, "n_ctx": 0},
        "ui_settings": {},
        "build_info": Config::read().build.info(),
        "cors_proxy_enabled": false,
    });
    reply::json(200, -1, body)
}
