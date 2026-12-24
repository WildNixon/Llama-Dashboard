//! One loaded model: its HTTP server, and the lines it says while loading and stopping.
use crate::{
    args::{self, Options},
    config::{Build, Config},
    engine::{Cancel, Engine, Event, Job},
    ledger::Ledger,
    log,
    reply::{self, Api, Finished, Shape},
    words,
};
use axum::{
    Router,
    body::{Body, Bytes},
    extract::{Request, State},
    http::StatusCode,
    middleware::{self, Next},
    response::Response,
    routing::{get, post},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tokio::sync::mpsc;

pub const READY: &str = "cmd_child_to_router:ready";
pub const INFO: &str = "cmd_child_to_router:info:";
pub const EXIT: &str = "cmd_router_to_child:exit";
pub const ROUTER_PORT: &str = "LLAMA_SERVER_ROUTER_PORT";

struct Server {
    engine: Arc<Engine>,
    metrics: bool,
}

type App = State<Arc<Server>>;

pub async fn run(options: &Options) -> i32 {
    let router: Option<u16> = std::env::var(ROUTER_PORT).ok().and_then(|p| p.parse().ok());
    let path = args::text(options, "model").unwrap_or_default().to_string();
    let file_name = std::path::Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let name = args::text(options, "alias").map_or(file_name, String::from);
    let host = args::text(options, "host").unwrap_or("127.0.0.1");
    let port = args::number(options, "port").unwrap_or(8080) as u16;
    let config = Config::read();

    say_hello(config.build);
    if router.is_some() {
        tokio::time::sleep(Duration::from_millis(config.late_port_ms)).await;
    }
    let listener = match crate::bind(host, port, config.build, false).await {
        Ok(listener) => listener,
        Err(code) => return code,
    };
    let port = listener.local_addr().map_or(port, |a| a.port());
    let ledger = Arc::new(Ledger::new(router));
    let engine = Arc::new(Engine::new(
        name,
        path,
        port,
        args::number(options, "ctx-size")
            .filter(|n| *n > 0)
            .unwrap_or(8192) as u64,
        args::number(options, "parallel")
            .filter(|n| *n > 0)
            .map(|n| n as u64),
        args::text(options, "spec-type").is_some_and(|t| t != "none"),
        ledger.clone(),
    ));
    let server = Arc::new(Server {
        engine: engine.clone(),
        metrics: options.contains_key("metrics"),
    });
    let serving = tokio::spawn(crate::serve(listener, routes(server)));

    if let Err(code) = load(&engine, config).await {
        return code;
    }
    if router.is_some() {
        let config = Config::read();
        // The newer build tells its router over a pipe of its own; here the router leaves these lines out of the log.
        log::raw(READY);
        log::raw(&format!("{INFO}{}", model_info(&engine, config.build)));
        if config.build == Build::B9524 {
            log::srv('I', "update_slots", "all slots are idle");
        }
        log::srv(
            'I',
            "operator()",
            "child server monitoring thread started, waiting for EOF on stdin...",
        );
    }

    let code = if router.is_some() {
        match wait_for_router().await {
            true => {
                log::srv('I', "operator()", "exit command received, exiting...");
                0
            }
            false => {
                log::srv(
                    'I',
                    "operator()",
                    "EOF on stdin detected, forcing shutdown...",
                );
                1
            }
        }
    } else {
        crate::stop_signal().await;
        0
    };
    ledger.end_all("error").await;
    if code == 0 {
        log::srv('I', "operator()", "operator(): cleaning up before exit...");
    }
    serving.abort();
    code
}

fn say_hello(build: Build) {
    match build {
        Build::B9524 => {
            log::line(
                'I',
                "log_info: verbosity = 3 (adjust with the `-lv N` CLI arg)",
            );
            log::line('I', "device_info:");
            log::srv('I', "init", "running without SSL");
            log::srv('I', "init", "using 8 threads for HTTP server");
        }
        Build::B13681 => {
            log::srv('I', "llama_server", "initializing ...");
            log::line(
                'I',
                "cmn  common_param: common_params_print_info: verbosity = 3 (adjust with the `-lv N` CLI arg)",
            );
        }
    }
}

/// Err with the exit code when the model cannot be loaded.
async fn load(engine: &Engine, config: Config) -> Result<(), i32> {
    let old = config.build == Build::B9524;
    if old {
        log::srv('I', "llama_server", "loading model");
    }
    let text = format!("loading model '{}'", engine.path);
    log::srv('I', "load_model", &text);
    tokio::time::sleep(Duration::from_millis(config.load_ms)).await;
    if config.hang_load.contains(&engine.name) {
        std::future::pending::<()>().await;
    }
    if config.die_load.contains(&engine.name) {
        return Err(139);
    }
    if config.fail_load.contains(&engine.name) || !std::path::Path::new(&engine.path).is_file() {
        log::line(
            'E',
            &format!(
                "llama_model_load_from_file_impl: failed to load model '{}'",
                engine.path
            ),
        );
        log::srv(
            'E',
            "load_model",
            &format!("failed to load model, '{}'", engine.path),
        );
        let who = if old { "llama_server" } else { "server_run_i" };
        log::srv('E', who, "exiting due to model loading error");
        return Err(1);
    }
    let n = engine.n_slots();
    if old {
        log::srv(
            'I',
            "load_model",
            &format!("initializing slots, n_slots = {n}"),
        );
        for id in 0..n {
            log::slot(
                'I',
                "load_model",
                id,
                -1,
                &format!("new slot, n_ctx = {}", engine.n_ctx),
            );
        }
        log::srv(
            'I',
            "load_model",
            "prompt cache is enabled, size limit: 8192 MiB",
        );
        log::line(
            'I',
            "init: chat template, example_format: '<|im_start|>system",
        );
        log::raw("You are a helpful assistant<|im_end|>");
        log::raw("'");
        log::srv('I', "llama_server", "model loaded");
        log::srv(
            'I',
            "llama_server",
            &format!("server is listening on http://127.0.0.1:{}", engine.port),
        );
    } else {
        log::srv(
            'I',
            "load_model",
            &format!(
                "initializing, n_slots = {n}, n_ctx_slot = {}, kv_unified = '{}'",
                engine.n_ctx, engine.auto_slots
            ),
        );
        log::srv('I', "server_run_i", "model loaded");
        log::srv(
            'I',
            "server_on_li",
            &format!("listening on http://localhost:{}", engine.port),
        );
    }
    engine.ready.store(true, Ordering::Release);
    Ok(())
}

fn model_info(engine: &Engine, build: Build) -> Value {
    let mut meta = json!({
        "vocab_type": 1, "n_vocab": 32000, "n_ctx": engine.n_ctx, "n_ctx_train": 131_072, "n_embd": 768,
        "n_params": 134_105_856, "size": std::fs::metadata(&engine.path).map_or(0, |m| m.len()),
    });
    if build == Build::B13681 {
        meta["ftype"] = json!("Q4_K - Medium");
    }
    json!({
        "id": engine.name, "aliases": [engine.name], "tags": [], "object": "model",
        "created": log::unix_now() as u64, "owned_by": "llamacpp", "meta": meta,
    })
}

/// True when the router said to exit, false when it is gone.
async fn wait_for_router() -> bool {
    let (tx, rx) = tokio::sync::oneshot::channel();
    // A plain thread, as a blocked read of stdin would hold up the runtime's shutdown.
    std::thread::spawn(move || {
        let told = std::io::stdin()
            .lines()
            .map_while(Result::ok)
            .any(|line| line.contains(EXIT));
        let _ = tx.send(told);
    });
    rx.await.unwrap_or(false)
}

fn routes(server: Arc<Server>) -> Router {
    let v1_models = || get(models);
    Router::new()
        .route("/slots", get(slots))
        .route("/metrics", get(metrics))
        .route("/props", get(props))
        .route("/v1/models", v1_models())
        .route("/models", v1_models())
        .route("/completion", post(plain))
        .route("/completions", post(plain))
        .route("/v1/completions", post(text))
        .route("/v1/chat/completions", post(chat))
        .route("/chat/completions", post(chat))
        .route_layer(middleware::from_fn_with_state(server.clone(), loading))
        .route("/health", get(health))
        .route("/v1/health", get(health))
        .route("/fake/ledger", get(ledger))
        .fallback(async || reply::not_found())
        .with_state(server)
}

async fn loading(State(server): App, request: Request, next: Next) -> Response {
    if server.engine.ready.load(Ordering::Acquire) {
        next.run(request).await
    } else {
        reply::error(503, -1, "unavailable_error", "Loading model")
    }
}

async fn health(State(server): App) -> Response {
    if server.engine.ready.load(Ordering::Acquire) {
        reply::json(200, -1, json!({"status": "ok"}))
    } else {
        reply::error(503, -1, "unavailable_error", "Loading model")
    }
}

async fn ledger(State(server): App) -> Response {
    reply::json(200, -1, json!(server.engine.ledger.all()))
}

async fn slots(State(server): App) -> Response {
    let task = server.engine.new_task();
    server.engine.wait_for_reading().await;
    reply::json(200, task, server.engine.slots())
}

async fn metrics(State(server): App) -> Response {
    let task = server.engine.new_task();
    if !server.metrics {
        let message = "This server does not support metrics endpoint. Start it with `--metrics`";
        return reply::error(501, task, "not_supported_error", message);
    }
    server.engine.wait_for_reading().await;
    let text = server.engine.metrics();
    reply::with_type(200, task, "text/plain; version=0.0.4", text)
}

async fn props(State(server): App) -> Response {
    let engine = &server.engine;
    let body = json!({
        "default_generation_settings": {"params": {"n_predict": -1, "temperature": 0.8}, "n_ctx": engine.n_ctx},
        "total_slots": engine.n_slots(),
        "model_alias": engine.name,
        "model_path": engine.path,
        "modalities": {"vision": false, "audio": false},
        "endpoint_slots": true,
        "endpoint_props": false,
        "endpoint_metrics": server.metrics,
        "chat_template": "",
        "build_info": Config::read().build.info(),
        "is_sleeping": false,
    });
    reply::json(200, -1, body)
}

async fn models(State(server): App) -> Response {
    let mut info = model_info(&server.engine, Config::read().build);
    info["id"] = json!(server.engine.name);
    reply::json(200, -1, json!({"object": "list", "data": [info]}))
}

async fn plain(State(server): App, body: Bytes) -> Response {
    generate(server, Api::Plain, &body).await
}

async fn text(State(server): App, body: Bytes) -> Response {
    generate(server, Api::Text, &body).await
}

async fn chat(State(server): App, body: Bytes) -> Response {
    generate(server, Api::Chat, &body).await
}

/// Stops the work when the client's connection goes away, which drops this.
struct Guard {
    tasks: Vec<i64>,
    cancel: Cancel,
    finished: bool,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if self.finished {
            return;
        }
        for task in &self.tasks {
            log::srv('W', "stop", &format!("cancel task, id_task = {task}"));
        }
        self.cancel.cancel();
    }
}

struct Asked {
    api: Api,
    build: Build,
    model: String,
    id: String,
    created: u64,
    n_predict: i64,
    n_probs: usize,
    include_usage: bool,
}

impl Asked {
    fn shape(&self) -> Shape<'_> {
        Shape {
            api: self.api,
            build: self.build,
            model: &self.model,
            id: &self.id,
            created: self.created,
            n_predict: self.n_predict,
            n_probs: self.n_probs,
        }
    }
}

/// The server's defaults, replaced by what the request asks for. The real one keeps them in 32 bits.
fn sampling(body: &Value) -> Value {
    let real = |key: &str, usual: f64| {
        let asked = body[key].as_f64().unwrap_or(usual);
        f64::from(asked as f32)
    };
    json!({
        "temperature": real("temperature", 0.8), "top_k": body["top_k"].as_i64().unwrap_or(40),
        "top_p": real("top_p", 0.95), "min_p": real("min_p", 0.05),
        "repeat_penalty": real("repeat_penalty", 1.0),
    })
}

async fn generate(server: Arc<Server>, api: Api, body: &[u8]) -> Response {
    let body: Value = match serde_json::from_slice(body) {
        Ok(Value::Object(map)) => Value::Object(map),
        _ => return reply::invalid("the request body is not a JSON object"),
    };
    let engine = &server.engine;
    let mut prompts = if api == Api::Chat {
        if !body["messages"].is_array() {
            return reply::invalid("'messages' is required");
        }
        vec![words::chat(&body["messages"])]
    } else {
        match body.get("prompt") {
            None => {
                return reply::invalid("[json.exception.out_of_range.403] key 'prompt' not found");
            }
            Some(Value::Array(items)) if items.is_empty() => {
                return reply::invalid("\"prompt\" must not be empty");
            }
            Some(prompt) => words::prompts(prompt),
        }
    };
    for prompt in &mut prompts {
        // The token every prompt starts with; only an empty one shows it here.
        if prompt.is_empty() {
            prompt.push("<s>".into());
        }
    }
    let number = |key: &str| body.get(key).and_then(Value::as_i64);
    let copies = number("n").or(number("n_cmpl")).unwrap_or(1).max(1) as usize;
    if copies > engine.n_slots() {
        return reply::invalid(
            "n_cmpl cannot be greater than the number of slots, please increase -np",
        );
    }
    let n_probs = match number("n_probs").or(number("top_logprobs")) {
        Some(n) => n,
        None if api == Api::Text => number("logprobs").unwrap_or(0),
        None if body["logprobs"] == true => 1,
        None => 0,
    };
    let asked = Asked {
        api,
        build: Config::read().build,
        model: engine.name.clone(),
        id: format!("chatcmpl-{:x}", words::hash(&log::unix_now().to_string())),
        created: log::unix_now() as u64,
        n_predict: number("n_predict")
            .or(number("max_completion_tokens"))
            .or(number("max_tokens"))
            .unwrap_or(16),
        n_probs: n_probs.max(0) as usize,
        include_usage: body["stream_options"]["include_usage"] == true,
    };

    let cancel = Cancel::new();
    let (tx, rx) = mpsc::unbounded_channel();
    let mut tasks = Vec::new();
    for prompt in &prompts {
        for copy in 0..copies {
            let task = engine.new_task();
            let job = Job {
                task,
                index: tasks.len(),
                tokens: prompt.clone(),
                n_predict: asked.n_predict,
                sampling: sampling(&body),
                cache: body.get("cache_prompt") != Some(&Value::Bool(false)),
                n_probs: asked.n_probs,
                child: copy > 0,
            };
            tasks.push(task);
            tokio::spawn(engine.clone().run(job, cancel.clone(), tx.clone()));
        }
    }
    drop(tx);
    let guard = Guard {
        tasks,
        cancel,
        finished: false,
    };
    if body["stream"] == true && guard.tasks.len() == 1 {
        stream(asked, guard, rx).await
    } else {
        whole(asked, guard, rx).await
    }
}

fn failure(event: Event, task: i64) -> Response {
    let Event::Failed {
        status,
        kind,
        message,
        sizes,
    } = event
    else {
        return reply::error(500, task, "server_error", "the request ended early");
    };
    let mut body = reply::error_body(status, kind, &message);
    if let Some((prompt, ctx)) = sizes {
        body["error"]["n_prompt_tokens"] = json!(prompt);
        body["error"]["n_ctx"] = json!(ctx);
    }
    reply::json(status, task, body)
}

async fn whole(asked: Asked, mut guard: Guard, mut rx: mpsc::UnboundedReceiver<Event>) -> Response {
    let task = guard.tasks[0];
    let mut done: Vec<Finished> = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            Event::Done(f) => done.push(*f),
            Event::Failed { .. } => {
                // With one task the engine has said its last word. The others of a batch are stopped.
                guard.finished = guard.tasks.len() == 1;
                return failure(event, task);
            }
            Event::Begin(_) | Event::Token(..) => {}
        }
    }
    guard.finished = true;
    done.sort_by_key(|f| f.index);
    reply::json(200, task, asked.shape().whole(&done))
}

async fn stream(
    asked: Asked,
    mut guard: Guard,
    mut rx: mpsc::UnboundedReceiver<Event>,
) -> Response {
    let task = guard.tasks[0];
    // The first event decides between an answer with an error status and a stream.
    let prompt = match rx.recv().await {
        Some(Event::Begin(prompt)) => prompt,
        Some(event) => {
            guard.finished = true;
            return failure(event, task);
        }
        None => return reply::error(503, task, "unavailable_error", "server is shutting down"),
    };
    let mut first: Vec<Value> = asked.shape().stream_head(0).into_iter().collect();
    let plain = asked.api == Api::Plain;
    let chunks = futures_util::stream::unfold(Some((asked, guard, rx)), move |state| {
        let head = std::mem::take(&mut first);
        async move {
            let (asked, mut guard, mut rx) = state?;
            if !head.is_empty() {
                return Some((
                    Ok::<_, std::io::Error>(sse(&head)),
                    Some((asked, guard, rx)),
                ));
            }
            match rx.recv().await {
                Some(Event::Token(token, n)) => {
                    let text = sse(&[asked.shape().stream_token(0, &token, n, prompt)]);
                    Some((Ok(text), Some((asked, guard, rx))))
                }
                Some(Event::Done(f)) => {
                    guard.finished = true;
                    let mut text = sse(&asked.shape().stream_tail(&f, asked.include_usage));
                    if !plain {
                        text += "data: [DONE]\n\n";
                    }
                    Some((Ok(text), None))
                }
                // Cut the connection: the answer has begun, so there is no status left to send.
                _ => Some((Err(std::io::Error::other("the generation failed")), None)),
            }
        }
    });
    let kind = "text/event-stream";
    reply::with_type(
        StatusCode::OK.as_u16(),
        task,
        kind,
        Body::from_stream(chunks),
    )
}

fn sse(chunks: &[Value]) -> String {
    chunks.iter().map(|c| format!("data: {c}\n\n")).collect()
}
