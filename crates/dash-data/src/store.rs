//! `dash.db`. All calls block; the owner runs them on one thread. WAL mode, so a crash loses at most the last second.
use dash_types::*;
use std::path::Path;

pub struct Store {}

#[derive(Debug, Clone, Default)]
pub struct CallFilter { pub n: u32, pub project: Option<String>, pub model: Option<String>, pub status: Option<CallStatus>, pub run: Option<i64>, pub before: Option<i64> }

/// One reading, about once a second. `None` is "not known" and is stored as null.
#[derive(Debug, Clone, Default)]
pub struct Sample { pub ts: f64, pub run_id: Option<i64>, pub gpu_util: Option<f64>, pub gpu_temp: Option<f64>, pub vram_mib: Option<f64>, pub models: Vec<ModelSample> }
#[derive(Debug, Clone, Default)]
pub struct ModelSample { pub model: String, pub tps: Option<f64>, pub ctx_used: Option<u64>, pub n_ctx: Option<u64>, pub spill_mib: Option<f64>, pub vram_mib: Option<f64>, pub limit_pct: Option<f64> }

#[derive(Debug, Clone, Default)]
pub struct HistoryQuery { pub metric: String, pub from: f64, pub to: f64, pub model: Option<String>, pub run: Option<i64>, pub points: u32 }

/// Names a log line for ever: which file (its first line's hash plus creation mark) and where in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogKey { pub file: String, pub offset: u64 }

#[allow(unused_variables)]
impl Store {
    /// Creates or upgrades the file. Refuses a file from a newer version, unchanged.
    pub fn open(path: &Path) -> anyhow::Result<Self> { todo!() }
    /// Old `calls.jsonl` rows, once. Returns how many were added; a second call adds none.
    pub fn import_calls(&mut self, jsonl: &Path) -> anyhow::Result<u64> { todo!() }
    /// Adds a call and returns its id. The same `key` twice gives the first row's id and changes nothing.
    pub fn add_call(&mut self, call: &Call, key: Option<&LogKey>) -> anyhow::Result<i64> { todo!() }
    /// Adds what the gateway knows (project, first-token time) to the row the log made, found by model, task and time.
    pub fn enrich_call(&mut self, id: i64, project: &str, ttft_ms: f64) -> anyhow::Result<()> { todo!() }
    pub fn calls(&self, f: &CallFilter) -> anyhow::Result<Vec<Call>> { todo!() }
    pub fn add_sample(&mut self, s: &Sample) -> anyhow::Result<()> { todo!() }
    pub fn history(&self, q: &HistoryQuery) -> anyhow::Result<History> { todo!() }
    pub fn start_run(&mut self, r: &Run) -> anyhow::Result<i64> { todo!() }
    pub fn end_run(&mut self, id: i64, status: RunStatus, at: f64) -> anyhow::Result<()> { todo!() }
    pub fn add_event(&mut self, run: i64, e: &RunEvent) -> anyhow::Result<()> { todo!() }
    /// With its summary worked out from the stored calls, samples and events.
    pub fn run(&self, id: i64) -> anyhow::Result<Option<Run>> { todo!() }
    pub fn runs(&self, project: Option<&str>, n: u32) -> anyhow::Result<Vec<Run>> { todo!() }
    pub fn open_runs(&self) -> anyhow::Result<Vec<Run>> { todo!() }
    pub fn compare(&self, a: i64, b: i64) -> anyhow::Result<Compare> { todo!() }
    /// (model, summary) over the last `days`, for the reuse report.
    pub fn reuse(&self, project: Option<&str>, days: f64) -> anyhow::Result<Vec<ModelSummary>> { todo!() }
    /// Median tokens per second of the model's last 200 good calls of 20 tokens or more.
    pub fn median_tps(&self, model: &str) -> anyhow::Result<Option<f64>> { todo!() }
    /// Small named values that outlive a restart: the log reader's place, the lease.
    pub fn get(&self, key: &str) -> anyhow::Result<Option<String>> { todo!() }
    pub fn set(&mut self, key: &str, value: Option<&str>) -> anyhow::Result<()> { todo!() }
    /// In one transaction: these calls, and this value. So a crash can neither lose nor repeat a call.
    pub fn commit_calls(&mut self, calls: &[(Call, LogKey)], key: &str, value: &str) -> anyhow::Result<Vec<i64>> { todo!() }
    pub fn delete_older_than(&mut self, ts: f64) -> anyhow::Result<()> { todo!() }
}
