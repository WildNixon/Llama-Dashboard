//! HTTP client for one llama-server (router or single model).
use serde_json::Value;
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Client { pub base: String }

/// `code` 0 means no answer.
#[derive(Debug, Clone, PartialEq)]
pub struct HttpError { pub code: u16, pub text: String }

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RouterModel {
    pub id: String, pub status: String, pub failed: bool, pub exit_code: Option<i64>, pub args: Vec<String>,
    pub path: Option<String>, pub port: Option<u16>, pub ctx_per_slot: Option<u64>, pub slots: Option<u32>, pub vision: bool,
    pub load_progress: Option<f64>,
}

/// One slot as the server reports it, after smoothing over differences between builds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RawSlot {
    pub id: i64, pub task: Option<i64>, pub busy: bool, pub n_ctx: u64,
    pub prompt_total: u64, pub prompt_processed: u64, pub prompt_cached: u64,
    pub decoded: u64, pub remaining: Option<i64>,
    /// Tokens held in the context now. Never counts output twice; never above n_ctx.
    pub ctx_used: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Metrics {
    pub prompt_tokens: f64, pub prompt_seconds: f64, pub out_tokens: f64, pub out_seconds: f64, pub deferred: u32,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Generation {
    pub text: String, pub prompt_tokens: u64, pub cached_tokens: u64, pub out_tokens: u64, pub prompt_ms: f64, pub gen_ms: f64,
    /// Per token: text, probability, and candidates as (text, probability). Only when `n_probs` was asked for.
    pub probs: Vec<(String, f64, Vec<(String, f64)>)>,
}

#[allow(unused_variables)]
impl Client {
    pub fn new(base: impl Into<String>) -> Self { Self { base: base.into() } }
    pub async fn alive(&self, timeout: Duration) -> bool { todo!() }
    pub async fn models(&self) -> Result<Vec<RouterModel>, HttpError> { todo!() }
    pub async fn v1_models(&self) -> Result<Vec<String>, HttpError> { todo!() }
    pub async fn load(&self, model: &str) -> Result<(), HttpError> { todo!() }
    pub async fn unload(&self, model: &str) -> Result<(), HttpError> { todo!() }
    /// Makes the router read its preset again.
    pub async fn reload_preset(&self) -> Result<(), HttpError> { todo!() }
    /// `model` None for a single-model server. Never causes a model to load.
    pub async fn slots(&self, model: Option<&str>, timeout: Duration) -> Result<Vec<RawSlot>, HttpError> { todo!() }
    pub async fn metrics(&self, model: Option<&str>, timeout: Duration) -> Result<Metrics, HttpError> { todo!() }
    pub async fn props(&self, model: Option<&str>) -> Result<Value, HttpError> { todo!() }
    /// Greedy completion on /completion, prompt cache off, fixed seed. Dropping the future cancels it on the server.
    pub async fn generate(&self, model: &str, prompt: &str, n_predict: u32, n_probs: u32, ignore_eos: bool) -> Result<Generation, HttpError> { todo!() }
}
