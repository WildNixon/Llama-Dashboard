//! HTTP client for one llama-server (router or single model).
use crate::ini::split_ctx;
use dash_types::{ModelMemory, SlotParams};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, MutexGuard},
    time::Duration,
};
use tokio::sync::watch;

const SHORT: Duration = Duration::from_secs(5);
/// Loading can first wait for another model to be unloaded.
const LOAD: Duration = Duration::from_secs(60);
/// How long a reading goes on in the background after its caller stopped waiting.
const READING: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
pub struct Client {
    pub base: String,
}

/// `code` 0 means no answer.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpError {
    pub code: u16,
    pub text: String,
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.code {
            0 => write!(f, "{}", self.text),
            code => write!(f, "{} (HTTP {code})", self.text),
        }
    }
}

impl std::error::Error for HttpError {}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RouterModel {
    pub id: String,
    pub status: String,
    pub failed: bool,
    pub exit_code: Option<i64>,
    pub args: Vec<String>,
    /// None for the `default` entry that b9524 adds, which is not a model.
    pub path: Option<String>,
    pub port: Option<u16>,
    pub ctx_per_slot: Option<u64>,
    pub slots: Option<u32>,
    pub vision: bool,
    pub load_progress: Option<f64>,
    pub memory: Option<ModelMemory>,
}

/// One slot as the server reports it, after smoothing over differences between builds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawSlot {
    pub id: i64,
    pub task: Option<i64>,
    pub busy: bool,
    pub n_ctx: u64,
    pub prompt_total: u64,
    pub prompt_processed: u64,
    pub prompt_cached: u64,
    pub decoded: u64,
    pub remaining: Option<i64>,
    /// Tokens held in the context now. Never counts output twice; never above n_ctx.
    pub ctx_used: u64,
    /// Only while busy.
    pub params: Option<SlotParams>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metrics {
    pub prompt_tokens: f64,
    pub prompt_seconds: f64,
    pub out_tokens: f64,
    pub out_seconds: f64,
    pub deferred: u32,
    /// Most tokens one slot has held.
    pub most_held: f64,
    pub busy_per_decode: f64,
    /// Tokens drafted and accepted. None on builds that do not count them, b9524 among them.
    pub drafted: Option<f64>,
    pub draft_accepted: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Generation {
    pub text: String,
    pub prompt_tokens: u64,
    pub cached_tokens: u64,
    pub out_tokens: u64,
    pub prompt_ms: f64,
    pub gen_ms: f64,
    /// Per token: text, probability, and candidates as (text, probability). Only when `n_probs` was asked for.
    pub probs: Vec<TokenProbs>,
}

pub type TokenProbs = (String, f64, Vec<(String, f64)>);

type Answer = Result<String, HttpError>;

/// No proxy: a system proxy must never see these requests. No connections kept open: llama-server has few threads.
static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .pool_max_idle_per_host(0)
        .build()
        .unwrap_or_default()
});

impl Client {
    pub fn new(base: impl Into<String>) -> Self {
        let base: String = base.into();
        Self {
            base: base.trim_end_matches('/').to_string(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    async fn get(&self, path: &str, timeout: Duration) -> Answer {
        answer(HTTP.get(self.url(path)).timeout(timeout)).await
    }

    async fn post(&self, path: &str, body: &Value, timeout: Duration) -> Answer {
        answer(HTTP.post(self.url(path)).json(body).timeout(timeout)).await
    }

    /// True when it answers and is ready for requests.
    pub async fn alive(&self, timeout: Duration) -> bool {
        self.get("/health", timeout).await.is_ok()
    }

    pub async fn models(&self) -> Result<Vec<RouterModel>, HttpError> {
        let list = parse(&self.get("/models", SHORT).await?)?;
        let models = list["data"].as_array().ok_or_else(not_understood)?;
        Ok(models.iter().map(router_model).collect())
    }

    pub async fn v1_models(&self) -> Result<Vec<String>, HttpError> {
        let list = parse(&self.get("/v1/models", SHORT).await?)?;
        let models = list["data"].as_array().ok_or_else(not_understood)?;
        let ids = models.iter().filter_map(|m| m["id"].as_str());
        Ok(ids.map(String::from).collect())
    }

    pub async fn load(&self, model: &str) -> Result<(), HttpError> {
        self.change("/models/load", model, "already running").await
    }

    pub async fn unload(&self, model: &str) -> Result<(), HttpError> {
        self.change("/models/unload", model, "not running").await
    }

    /// `done` is what the server says when there is nothing left to do.
    async fn change(&self, path: &str, model: &str, done: &str) -> Result<(), HttpError> {
        match self.post(path, &json!({"model": model}), LOAD).await {
            Ok(_) => Ok(()),
            Err(e) if e.text.contains(done) => Ok(()),
            Err(e) if e.code == 404 => Err(HttpError {
                code: 404,
                text: format!("Model '{model}' is not in models.ini."),
            }),
            Err(e) => Err(e),
        }
    }

    /// Makes the router read its preset again.
    pub async fn reload_preset(&self) -> Result<(), HttpError> {
        self.get("/models?reload=1", LOAD).await.map(drop)
    }

    /// `model` None for a single-model server. Never causes a model to load.
    pub async fn slots(
        &self,
        model: Option<&str>,
        timeout: Duration,
    ) -> Result<Vec<RawSlot>, HttpError> {
        let slots = parse(&self.reading("/slots", model, timeout).await?)?;
        let slots = slots.as_array().ok_or_else(not_understood)?;
        Ok(slots.iter().map(raw_slot).collect())
    }

    pub async fn metrics(
        &self,
        model: Option<&str>,
        timeout: Duration,
    ) -> Result<Metrics, HttpError> {
        Ok(parse_metrics(
            &self.reading("/metrics", model, timeout).await?,
        ))
    }

    pub async fn props(&self, model: Option<&str>) -> Result<Value, HttpError> {
        parse(&self.get(&for_model("/props", model), SHORT).await?)
    }

    /// Greedy completion on /completion, prompt cache off, fixed seed. Dropping the future cancels it on the server.
    pub async fn generate(
        &self,
        model: &str,
        prompt: &str,
        n_predict: u32,
        n_probs: u32,
        ignore_eos: bool,
    ) -> Result<Generation, HttpError> {
        let body = json!({
            "model": model, "prompt": prompt, "n_predict": n_predict, "n_probs": n_probs, "ignore_eos": ignore_eos,
            "temperature": 0, "seed": 42, "cache_prompt": false,
            // Streamed, because the b9524 router notices that a client has left only when it has something to pass on.
            "stream": true,
        });
        // No time limit of its own: a long answer on a slow model is not an error.
        let mut response = send(HTTP.post(self.url("/completion")).json(&body)).await?;
        let mut out = Generation::default();
        let mut waiting = Vec::new();
        loop {
            let piece = response.chunk().await.map_err(failed)?;
            let ended = piece.is_none();
            // The last line may come without a line end.
            waiting.extend_from_slice(piece.as_deref().unwrap_or(b"\n"));
            while let Some(end) = waiting.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = waiting.drain(..=end).collect();
                if add_streamed(&mut out, &line)? {
                    return Ok(out);
                }
            }
            if ended {
                return Err(HttpError {
                    code: 0,
                    text: "llama-server ended the answer early. See the end of its log".into(),
                });
            }
        }
    }

    /// /slots and /metrics are tasks inside llama-server, and b9524 answers them only between batches. Going away early
    /// would leave a `cancel task` line in its log, the same as a user's cancelled call. So a reading that takes too
    /// long goes on in the background, and later callers wait for that same one.
    async fn reading(&self, path: &str, model: Option<&str>, timeout: Duration) -> Answer {
        let url = self.url(&for_model(path, model));
        let mut result = {
            let mut running = readings();
            match running.get(&url) {
                Some(result) => result.clone(),
                None => {
                    let (tx, rx) = watch::channel(None);
                    running.insert(url.clone(), rx.clone());
                    let ended = Ended(url.clone());
                    let request = HTTP.get(&url).timeout(READING);
                    tokio::spawn(async move {
                        let result = answer(request).await;
                        drop(ended);
                        let _ = tx.send(Some(result));
                    });
                    rx
                }
            }
        };
        let waited = tokio::time::timeout(timeout, result.wait_for(Option::is_some)).await;
        match waited {
            Ok(Ok(value)) => value.clone().unwrap_or_else(|| Err(no_answer(&self.base))),
            Ok(Err(_)) => Err(no_answer(&self.base)),
            Err(_) => Err(HttpError {
                code: 0,
                text: format!("no answer from {url} within {:.1} s", timeout.as_secs_f64()),
            }),
        }
    }
}

/// Address of each reading in progress, to its result.
type Readings = HashMap<String, watch::Receiver<Option<Answer>>>;
static READINGS: LazyLock<Mutex<Readings>> = LazyLock::new(Mutex::default);

fn readings() -> MutexGuard<'static, Readings> {
    READINGS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Takes a reading off the list, also when its task is dropped halfway.
struct Ended(String);

impl Drop for Ended {
    fn drop(&mut self) {
        readings().remove(&self.0);
    }
}

fn for_model(path: &str, model: Option<&str>) -> String {
    match model {
        Some(id) => format!("{path}?model={}&autoload=false", encode(id)),
        None => path.to_string(),
    }
}

fn encode(text: &str) -> String {
    let keep = |b: u8| b.is_ascii_alphanumeric() || b"-_.~".contains(&b);
    text.bytes()
        .map(|b| {
            if keep(b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn failed(e: reqwest::Error) -> HttpError {
    let place = e.url().map(ToString::to_string).unwrap_or_default();
    let text = if e.is_connect() {
        return no_answer(&place);
    } else if e.is_timeout() {
        format!("no answer from {place} in time")
    } else {
        format!("the answer from {place} broke off: {}", e.without_url())
    };
    HttpError { code: 0, text }
}

/// Err for every status but success.
async fn send(request: reqwest::RequestBuilder) -> Result<reqwest::Response, HttpError> {
    let response = request.send().await.map_err(failed)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let text = response.text().await.map_err(failed)?;
    Err(HttpError {
        code: status.as_u16(),
        text: error_text(&text, status.as_u16()),
    })
}

async fn answer(request: reqwest::RequestBuilder) -> Answer {
    send(request).await?.text().await.map_err(failed)
}

/// llama-server's own words, wherever this build puts them.
fn error_text(body: &str, code: u16) -> String {
    let json: Value = serde_json::from_str(body).unwrap_or(Value::Null);
    let error = &json["error"];
    let message = error["message"].as_str().or(error.as_str());
    let text = message.unwrap_or(body).trim();
    if text.is_empty() {
        return format!("llama-server answered with code {code} and no text");
    }
    text.chars().take(500).collect()
}

fn no_answer(place: &str) -> HttpError {
    HttpError {
        code: 0,
        text: format!("nothing answers at {place}. Check that llama-server is running"),
    }
}

fn not_understood() -> HttpError {
    HttpError {
        code: 200,
        text:
            "the answer has a form this dashboard does not know. Is another program on this port?"
                .into(),
    }
}

fn parse(text: &str) -> Result<Value, HttpError> {
    serde_json::from_str(text).map_err(|_| not_understood())
}

fn router_model(m: &Value) -> RouterModel {
    let status = &m["status"];
    let args: Vec<String> = status["args"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    let arg = |names: &[&str]| {
        let at = args.iter().position(|a| names.contains(&a.as_str()))?;
        args.get(at + 1).map(String::as_str)
    };
    let settings = split_ctx(arg(&["--ctx-size", "-c"]), arg(&["--parallel", "-np"]));
    let progress = &status["progress"];
    RouterModel {
        id: m["id"].as_str().unwrap_or_default().to_string(),
        status: status["value"].as_str().unwrap_or("unknown").to_string(),
        failed: status["failed"] == true,
        exit_code: status["exit_code"].as_i64(),
        path: arg(&["--model", "-m"]).map(String::from),
        port: arg(&["--port"])
            .and_then(|p| p.parse().ok())
            .filter(|p| *p != 0),
        ctx_per_slot: settings.ctx,
        slots: settings.slots,
        vision: arg(&["--mmproj", "-mm"]).is_some(),
        load_progress: progress.as_f64().or(progress["value"].as_f64()),
        memory: memory(&m["memory"]),
        args,
    }
}

/// b13681 measures a model at its smallest and largest context (`min`, `max`), and says what a loaded one took
/// (`effective`). Main memory has `kind` `host` and does not count here.
fn memory(m: &Value) -> Option<ModelMemory> {
    const MIB: f64 = 1_048_576.0;
    let on_card = |part: &Value, keys: &[&str]| -> f64 {
        let devices = part["devices"].as_array().into_iter().flatten();
        let bytes = devices
            .filter(|d| d["kind"] == "device")
            .flat_map(|d| keys.iter().filter_map(|k| d[*k].as_f64()));
        bytes.sum::<f64>() / MIB
    };
    m.as_object()?;
    let loaded = on_card(&m["effective"], &["model", "context", "compute"]);
    let least = &m["min"];
    let n_ctx = least["n_ctx"].as_f64().filter(|n| *n > 0.0);
    Some(ModelMemory {
        status: m["status"].as_str().unwrap_or("unknown").to_string(),
        loaded_mib: (loaded > 0.0).then(|| loaded.round()),
        fixed_mib: n_ctx.map(|_| on_card(least, &["model", "compute"]).round()),
        mib_per_token: n_ctx.map(|n| on_card(least, &["context"]) / n),
    })
}

fn slot_params(p: &Value) -> Option<SlotParams> {
    p.as_object()?;
    // The server holds these in 32 bits, so 0.8 comes as 0.800000011920929.
    let number = |k: &str| (p[k].as_f64()? as f32).to_string().parse().ok();
    Some(SlotParams {
        temperature: number("temperature"),
        top_k: p["top_k"].as_i64(),
        top_p: number("top_p"),
        min_p: number("min_p"),
        repeat_penalty: number("repeat_penalty"),
        n_predict: p["n_predict"].as_i64(),
    })
}

fn raw_slot(s: &Value) -> RawSlot {
    let next = match &s["next_token"] {
        Value::Array(list) => list.first().unwrap_or(&Value::Null),
        other => other,
    };
    let number = |v: &Value| v.as_u64().unwrap_or(0);
    let busy = s["is_processing"] == true;
    let task = s["id_task"].as_i64().filter(|t| *t >= 0);
    let n_ctx = number(&s["n_ctx"]);
    // Prompt and output that the slot holds, so it grows while generating.
    let held = number(&s["n_prompt_tokens"]);
    let processed = number(&s["n_prompt_tokens_processed"]);
    let cached = number(&s["n_prompt_tokens_cache"]);
    let decoded = number(&next["n_decoded"]);
    let read = processed + cached;
    let used = held.max(read + decoded).min(n_ctx);
    RawSlot {
        id: s["id"].as_i64().unwrap_or(0),
        task,
        busy,
        n_ctx,
        prompt_total: if decoded > 0 && read > 0 {
            read
        } else {
            held.max(read)
        },
        prompt_processed: processed,
        prompt_cached: cached,
        decoded: if busy { decoded } else { 0 },
        remaining: next["n_remain"].as_i64().filter(|n| busy && *n >= 0),
        ctx_used: if busy || task.is_some() { used } else { 0 },
        params: slot_params(&s["params"]).filter(|_| busy),
    }
}

fn parse_metrics(text: &str) -> Metrics {
    let mut out = Metrics::default();
    for line in text.lines() {
        let Some((name, value)) = line
            .strip_prefix("llamacpp:")
            .and_then(|l| l.split_once(char::is_whitespace))
        else {
            continue;
        };
        let Some(value) = value.trim().parse::<f64>().ok().filter(|v| v.is_finite()) else {
            continue;
        };
        match name {
            "prompt_tokens_total" => out.prompt_tokens = value,
            "prompt_seconds_total" => out.prompt_seconds = value,
            "tokens_predicted_total" => out.out_tokens = value,
            "tokens_predicted_seconds_total" => out.out_seconds = value,
            "requests_deferred" => out.deferred = value as u32,
            "n_tokens_max" => out.most_held = value,
            "n_busy_slots_per_decode" => out.busy_per_decode = value,
            "spec_decode_num_draft_tokens_total" => out.drafted = Some(value),
            "spec_decode_num_accepted_tokens_total" => out.draft_accepted = Some(value),
            _ => {}
        }
    }
    out
}

/// Adds one line of a streamed answer. True at the last one, which has the numbers.
fn add_streamed(out: &mut Generation, line: &[u8]) -> Result<bool, HttpError> {
    let line = String::from_utf8_lossy(line);
    let Some((_, data)) = line
        .split_once(": ")
        .filter(|(kind, _)| matches!(*kind, "data" | "error"))
    else {
        return Ok(false);
    };
    let v = parse(data)?;
    if v["error"].is_object() || line.starts_with("error") {
        let code = v["error"]["code"]
            .as_u64()
            .or(v["code"].as_u64())
            .unwrap_or(500) as u16;
        let message = v["message"].as_str().map(String::from);
        let text = message.unwrap_or_else(|| error_text(data, code));
        return Err(HttpError { code, text });
    }
    out.text += v["content"].as_str().ok_or_else(not_understood)?;
    let probs = v["completion_probabilities"].as_array();
    out.probs.extend(probs.into_iter().flatten().map(token));
    if v["stop"] != true {
        return Ok(false);
    }
    let number = |v: &Value| v.as_u64().unwrap_or(0);
    let timings = &v["timings"];
    out.prompt_tokens = number(&v["tokens_evaluated"]);
    out.cached_tokens = number(&timings["cache_n"]);
    out.out_tokens = number(&v["tokens_predicted"]);
    out.prompt_ms = timings["prompt_ms"].as_f64().unwrap_or(0.0);
    out.gen_ms = timings["predicted_ms"].as_f64().unwrap_or(0.0);
    Ok(true)
}

fn token(t: &Value) -> TokenProbs {
    let one = |t: &Value| {
        let p = t["prob"].as_f64().or(t["logprob"].as_f64().map(f64::exp));
        (
            t["token"].as_str().unwrap_or_default().to_string(),
            p.unwrap_or(0.0),
        )
    };
    let (text, p) = one(t);
    let top = t["top_logprobs"].as_array().or(t["top_probs"].as_array());
    (
        text,
        p,
        top.map(|l| l.iter().map(one).collect()).unwrap_or_default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_as_the_router_measures_it() {
        // From a real b13681 without a card: nothing of it is on one.
        let part = |kind: &str| {
            json!({"n_ctx": 2048, "devices": [{"kind": kind, "name": "x",
                "model": 536423424, "context": 75497472, "compute": 74469376}]})
        };
        let answer = |kind: &str| {
            json!({"status": "measured", "min": part(kind), "max": part(kind),
                "effective": part(kind)})
        };
        let host = memory(&answer("host")).unwrap();
        assert_eq!((host.status.as_str(), host.loaded_mib), ("measured", None));
        let card = memory(&answer("device")).unwrap();
        assert_eq!(
            (card.loaded_mib, card.fixed_mib, card.mib_per_token),
            (Some(655.0), Some(583.0), Some(72.0 / 2048.0))
        );
        let odd = json!({"status": 3, "min": null, "effective": {"devices": [7]}});
        assert_eq!(memory(&odd).unwrap().status, "unknown");
        assert_eq!(memory(&Value::Null), None);
    }

    #[test]
    fn counters_that_a_build_does_not_have() {
        let old = parse_metrics("llamacpp:n_tokens_max 74\nllamacpp:n_busy_slots_per_decode 1.5\n");
        assert_eq!((old.most_held, old.busy_per_decode), (74.0, 1.5));
        assert_eq!((old.drafted, old.draft_accepted), (None, None));
        let new = parse_metrics(
            "llamacpp:spec_decode_num_draft_tokens_total 9\nllamacpp:spec_decode_num_accepted_tokens_total 4\n",
        );
        assert_eq!((new.drafted, new.draft_accepted), (Some(9.0), Some(4.0)));
    }

    /// From a real b9524 after 18 prompt tokens, 10 of them reused, and 5 of output.
    #[test]
    fn a_generating_slot() {
        let slot = raw_slot(&json!({
            "id": 3, "n_ctx": 512, "is_processing": true, "id_task": 7, "n_prompt_tokens": 22,
            "n_prompt_tokens_processed": 8, "n_prompt_tokens_cache": 10,
            "next_token": [{"has_next_token": true, "n_remain": 11, "n_decoded": 5}],
        }));
        assert_eq!(
            (slot.prompt_total, slot.ctx_used, slot.decoded),
            (18, 23, 5)
        );
        assert_eq!((slot.task, slot.remaining), (Some(7), Some(11)));
    }

    #[test]
    fn slots_that_are_reading_idle_full_or_never_used() {
        let reading = raw_slot(&json!({
            "id": 0, "n_ctx": 512, "is_processing": true, "id_task": 1, "n_prompt_tokens": 400,
            "n_prompt_tokens_processed": 0, "n_prompt_tokens_cache": 0, "next_token": {"n_remain": -1, "n_decoded": 0},
        }));
        assert_eq!(
            (reading.prompt_total, reading.ctx_used, reading.remaining),
            (400, 400, None)
        );
        let full = raw_slot(&json!({
            "id": 0, "n_ctx": 512, "is_processing": false, "id_task": 1, "n_prompt_tokens": 511,
            "n_prompt_tokens_processed": 500, "n_prompt_tokens_cache": 0, "next_token": [{"n_decoded": 12}],
        }));
        assert_eq!((full.ctx_used, full.decoded, full.busy), (512, 0, false));
        let unused =
            raw_slot(&json!({"id": 0, "n_ctx": 512, "speculative": false, "is_processing": false}));
        assert_eq!(
            unused,
            RawSlot {
                n_ctx: 512,
                ..RawSlot::default()
            }
        );
        assert_eq!(raw_slot(&json!("nonsense")), RawSlot::default());
    }

    #[test]
    fn errors_in_every_shape() {
        assert_eq!(
            error_text(r#"{"error":{"message":"m","code":400}}"#, 400),
            "m"
        );
        assert_eq!(error_text(r#"{"error":"plain"}"#, 400), "plain");
        assert_eq!(error_text("proxy error: x\n", 500), "proxy error: x");
        assert!(error_text("", 500).contains("500"));
    }

    #[test]
    fn a_stream_that_fails_halfway() {
        let mut out = Generation::default();
        assert_eq!(
            add_streamed(&mut out, b"data: {\"content\":\"a\",\"stop\":false}\n"),
            Ok(false)
        );
        assert_eq!(add_streamed(&mut out, b"\n"), Ok(false));
        let line = b"data: {\"error\":{\"code\":500,\"message\":\"Compute error.\"}}\n";
        let error = add_streamed(&mut out, line).unwrap_err();
        assert_eq!(
            (error.code, error.text.as_str(), out.text.as_str()),
            (500, "Compute error.", "a")
        );
    }

    #[test]
    fn names_are_safe_in_an_address() {
        assert_eq!(encode("a b&c=d/ü"), "a%20b%26c%3Dd%2F%C3%BC");
    }
}
