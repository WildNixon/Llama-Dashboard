//! Data shared by the program and the page. This file is the contract: field names here are the JSON names.
//! Fields marked "(old)" already exist in the Python dashboard's API and must keep their name and meaning.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

macro_rules! data {($($(#[$m:meta])* pub struct $n:ident {$($body:tt)*})*) => {$(
    $(#[$m])* #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)] #[serde(default)] pub struct $n {$($body)*}
)*}}
macro_rules! words {($($(#[$m:meta])* pub enum $n:ident {$($(#[$vm:meta])* $v:ident),* $(,)?})*) => {$(
    $(#[$m])* #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
    #[serde(rename_all = "snake_case")] pub enum $n {$($(#[$vm])* $v),*}
)*}}

words! {
    /// Server phase. `stopped starting running stopping crashed` are (old).
    pub enum Phase { #[default] Stopped, Starting, Running, Stopping, Crashed }
    /// What a loaded model is doing right now.
    pub enum Activity {
        /// Nothing in progress, and the server answered.
        #[default] Idle,
        /// Working through the prompt; no output yet.
        Reading,
        Generating,
        /// The process is alive but did not answer the last reading. Never shown as idle.
        NotAnswering,
    }
    /// What a slot is doing.
    pub enum SlotPhase { #[default] Idle, Reading, Writing }
    pub enum CallStatus {
        #[default] Ok,
        /// Refused before any work, for example a prompt larger than the context.
        Rejected,
        /// Started, then failed.
        Error,
        /// The client went away before the end.
        Cancelled,
        /// Finished because the context was full.
        Truncated,
    }
    /// Where the numbers in a call came from.
    pub enum CallSource { #[default] Log, Counter, Gateway }
    pub enum LeaseStatus {
        #[default] Free,
        /// Waiting for the card.
        Queued,
        /// First in line, but the user must press Allow.
        NeedsAllow,
        /// Granted; the profile is being set up.
        Preparing,
        /// Granted and ready to use.
        Active,
        Refused, Released, Expired, Failed,
    }
    pub enum Severity { #[default] Info, Warning, Problem }
    pub enum RunStatus { #[default] Active, Finished, Failed, Abandoned }
    pub enum BenchStatus { #[default] Idle, Running, Done, Cancelled, Failed }
}

/// One finished, refused or failed request. Rows of GET /api/calls.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Call {
    pub time: String,            // (old) local "YYYY-MM-DDTHH:MM:SS", when it ended
    pub ts: f64,                 // (old) unix seconds, when it ended
    pub model: String,           // (old)
    pub profile: Option<String>, // (old)
    pub prompt_tokens: u64,      // (old) NEW prompt tokens processed, reused ones not included
    pub prompt_s: f64,           // (old)
    pub out_tokens: u64,         // (old)
    pub gen_s: f64,              // (old)
    pub total_s: f64,            // (old)
    pub gen_tps: Option<f64>,    // (old)
    pub id: i64,
    pub project: Option<String>,
    pub run_id: Option<i64>,
    pub engine: String,
    pub task: Option<i64>,
    pub status: CallStatus,
    /// Why it was not `ok`, in plain words plus the server's own text.
    pub reason: Option<String>,
    pub reused_tokens: u64,
    /// `reused_tokens`, or null where that is not known. Filled in by `with_cached`.
    pub cached_tokens: Option<u64>,
    pub n_ctx: Option<u64>,
    /// First-token time in ms. Exact through the gateway; otherwise prompt time, without waiting time.
    pub ttft_ms: Option<f64>,
    pub ttft_exact: bool,
    pub draft_tokens: Option<u64>,
    pub draft_accepted: Option<u64>,
    pub source: CallSource,
    /// True when the call ended while the dashboard was closed and was read from the log later.
    pub caught_up: bool,
    /// False when the counts of a cancelled or failed call could not be read. They are then 0 and mean nothing.
    pub tokens_known: bool,
}

impl Default for Call {
    /// A row without `tokens_known` was written before there was one, and its counts are real.
    fn default() -> Self {
        Self {
            time: String::new(),
            ts: 0.0,
            model: String::new(),
            profile: None,
            prompt_tokens: 0,
            prompt_s: 0.0,
            out_tokens: 0,
            gen_s: 0.0,
            total_s: 0.0,
            gen_tps: None,
            id: 0,
            project: None,
            run_id: None,
            engine: String::new(),
            task: None,
            status: CallStatus::default(),
            reason: None,
            reused_tokens: 0,
            cached_tokens: None,
            n_ctx: None,
            ttft_ms: None,
            ttft_exact: false,
            draft_tokens: None,
            draft_accepted: None,
            source: CallSource::default(),
            caught_up: false,
            tokens_known: true,
        }
    }
}

impl Call {
    /// Sets `cached_tokens`. The server's counters do not tell what each call reused.
    pub fn with_cached(mut self) -> Self {
        let known = self.tokens_known && self.source != CallSource::Counter;
        self.cached_tokens = known.then_some(self.reused_tokens);
        self
    }
}

data! {
    /// GET /api/state, and each `state` event on GET /api/events.
    pub struct State {
        pub ok: bool,                 // (old)
        pub ready: bool,              // (old) false until the first reading is done
        pub time: f64,                // (old) unix seconds when this reading finished
        pub version: String,
        pub server: Server,           // (old)
        pub models: Vec<Model>,       // (old) sorted by lower-cased id
        pub gpu: Option<Vec<Gpu>>,    // (old) null when it cannot be read
        pub watched: Vec<Watched>,    // (old)
        pub log: Vec<String>,         // (old) last 120 lines
        pub profile: ProfileState,    // (old)
        pub calls: Vec<Call>,         // (old) last 15, oldest first
        pub defaults: ModelSettings,  // (old)
        pub projects: Vec<Project>,
        pub lease: LeaseState,
        pub run: Option<Run>,
        pub findings: Vec<Finding>,
        pub bench: Option<Bench>,
        /// False when the log reader is behind or its format is unknown, so calls come from counters.
        pub calls_exact: bool,
        pub notices: Vec<String>,
        /// The last 60 things the dashboard did, oldest first: local "HH:MM:SS", and what.
        pub events: Vec<(String, String)>,
    }
    pub struct Server {
        pub phase: Phase, pub pid: Option<u32>, pub port: u16, pub responsive: Option<bool>,
        pub uptime: Option<i64>, pub message: String, pub models_max: u32, pub exe: String,
        pub url: String, pub children: usize,                             // all (old)
        pub engine: String, pub build: Option<String>,
        /// What is happening, in words, while an action runs ("Loading X", "Testing X"). Empty otherwise.
        pub step: String,
        pub restarts: u32,
    }
    pub struct Model {
        pub id: String, pub path: String, pub size: Option<u64>,
        /// (old) `unloaded loading loaded unloading failed unknown sleeping`
        pub status: String,
        pub exit_code: Option<i64>, pub missing: bool, pub ctx: Option<u64>, pub slots_conf: Option<u32>,
        pub vision: bool, pub port: Option<u16>, pub stats: Option<Stats>, // all (old)
        pub activity: Option<Activity>,        // set when loaded
        /// 0 to 1 while loading, when the build reports it.
        pub load_progress: Option<f64>,
        pub pid: Option<u32>,
        pub vram_dedicated_mib: Option<f64>, pub vram_shared_mib: Option<f64>,
        pub speed: Option<SpeedLimit>,
        /// What the router measured. Only on builds that do, and only when started with `--models-memory-margin`.
        pub memory: Option<ModelMemory>,
    }
    /// Graphics memory by the router's own measurement.
    pub struct ModelMemory {
        /// The router's word, for example `measured`.
        pub status: String,
        /// What the loaded model takes on the card.
        pub loaded_mib: Option<f64>,
        /// Model and working memory, whatever the context.
        pub fixed_mib: Option<f64>,
        /// What each token of context adds.
        pub mib_per_token: Option<f64>,
    }
    pub struct Stats {
        pub slots: Vec<Slot>, pub slots_ok: bool, pub tps_live: f64, pub busy: u32,
        /// (old) name kept; now the speed of the LAST finished call, not an average since load.
        pub tps_avg: f64,
        pub prompt_tps_avg: f64, pub tokens_out: u64, pub tokens_in: u64, pub deferred: u32,
        /// Unix seconds of the last successful reading. Values are kept, not zeroed, when a reading fails.
        pub read_at: f64,
        pub waits: Waits,
        /// Most tokens one slot has held since the model was loaded.
        pub ctx_peak: u64,
        /// Slots at work in each decode, on average.
        pub busy_per_decode: f64,
        /// Since the model was loaded. From the calls seen, on builds that do not count these.
        pub drafted: u64, pub draft_accepted: u64,
    }
    /// Queueing for a slot in the last 5 minutes, in seconds.
    pub struct Waits {
        /// Queues that are over.
        pub count: u32,
        pub longest: f64,
        /// How long there has been a queue now, else null.
        pub now: Option<f64>,
    }
    pub struct Slot {
        pub id: i64, pub busy: bool, pub task: Option<i64>, pub n_ctx: u64, pub ctx_used: u64,
        pub decoded: u64, pub remaining: Option<i64>, pub tps: f64,        // all (old)
        pub activity: Activity,
        pub prompt_total: u64, pub prompt_done: u64,
        /// 0 to 1 while reading, when known.
        pub prompt_progress: Option<f64>,
        pub phase: SlotPhase,
        /// Prompt tokens that the call in the slot reused.
        pub cached: u64,
        /// Null when idle.
        pub params: Option<SlotParams>,
    }
    /// The call's own settings, as far as the server tells them.
    pub struct SlotParams {
        pub temperature: Option<f64>, pub top_k: Option<i64>, pub top_p: Option<f64>, pub min_p: Option<f64>,
        pub repeat_penalty: Option<f64>, pub n_predict: Option<i64>,
    }
    /// Measured speed against the most the card's memory could allow.
    pub struct SpeedLimit { pub limit_tps: f64, pub last_tps: f64, pub percent: f64 }
    pub struct Gpu {
        pub name: String, pub used_mib: Option<f64>, pub total_mib: Option<f64>,
        pub util: Option<f64>, pub temp: Option<f64>,                      // all (old)
        /// GB/s, from config or from the driver's memory clock and bus width.
        pub bandwidth_gbs: Option<f64>,
    }
    pub struct Watched {
        pub port: u16, pub name: String, pub up: bool, pub llama: bool, pub model: Option<String>,
        pub pid: Option<u32>, pub stats: Option<Stats>, pub note: String,  // all (old)
        pub group: String,
    }
    pub struct ProfileState {
        pub names: Vec<ProfileName>, pub active: Option<String>, pub applying: Option<String>,
        /// Whose profile `active` and `applying` are: two projects may use one name.
        pub active_project: Option<String>, pub applying_project: Option<String>,
        pub check: Option<Readiness>,                                      // all (old)
    }
    pub struct ProfileName { pub name: String, pub description: String, pub models: Vec<String>, pub project: String }
    /// GET /api/profile/ready (old), plus `test` in each model.
    pub struct Readiness {
        /// `project` is the project's id. None when no profile was found.
        pub profile: Option<String>, pub project: Option<String>, pub ready: bool, pub problems: Vec<String>, pub warnings: Vec<String>,
        pub models: Vec<ReadyModel>, pub time: String, pub server: Option<ReadyServer>, pub gpu: Option<ReadyGpu>,
    }
    pub struct ReadyServer { pub url: String, pub pid: Option<u32>, pub phase: Phase, pub pid_is_listener: bool }
    pub struct ReadyGpu { pub name: String, pub total_mib: f64, pub used_mib: f64, pub free_mib: f64 }
    pub struct ReadyModel {
        pub id: String, pub role: String, pub path: String, pub size_bytes: u64, pub status: String,
        pub ctx_asked: Option<u64>, pub ctx: Option<u64>, pub slots_asked: Option<u32>, pub slots: Option<u32>,
        pub pid: Option<u32>, pub vram_dedicated_mib: Option<f64>, pub vram_shared_mib: Option<f64>,
        pub vram_dedicated_at_load_mib: Option<f64>, pub listed_in_v1_models: bool, pub args: Vec<String>, // (old)
        pub test: Option<TestGen>,
    }
    pub struct TestGen { pub ok: bool, pub tokens: u64, pub tps: f64, pub min_tps: Option<f64>, pub error: Option<String>, pub time: String }
    pub struct ModelSettings { pub ctx: Option<u64>, pub slots: Option<u32> } // (old)

    pub struct Project {
        /// The file's stem, used in URLs: `[a-z0-9-]+`. Profiles from profiles.json belong to `default`.
        pub id: String,
        pub name: String, pub engine: Option<String>, pub auto_restart: bool, pub allow_unattended: bool,
        pub blocked_by: Vec<String>, pub profiles: Vec<Profile>,
        /// Set when the file could not be used; the other fields are then best effort.
        pub error: Option<String>,
        /// Keys in the file that mean nothing. The project works without them.
        pub warnings: Vec<String>,
    }
    pub struct Profile {
        pub name: String, pub description: String, pub models: Vec<ProfileModel>, pub load_timeout_s: u64,
        pub models_max: Option<u32>,
        /// Extra entries for the whole preset, for example `cache-ram`.
        pub flags: BTreeMap<String, String>,
    }
    pub struct ProfileModel {
        pub id: String, pub role: String, pub ctx: Option<u64>, pub slots: Option<u32>,
        pub flags: BTreeMap<String, String>,
        /// "Ready" fails below this speed in the test generation.
        pub min_tps: Option<f64>,
    }
    pub struct LeaseState { pub holder: Option<Lease>, pub queue: Vec<Lease> }
    pub struct Lease {
        pub id: String, pub project: String, pub profile: String, pub status: LeaseStatus,
        pub since: f64, pub expires: Option<f64>, pub ttl_s: u64,
        /// True when made by the old /api/profile/apply rather than asked for.
        pub implicit: bool,
        pub message: String, pub run_id: Option<i64>,
        /// Place in the queue, from 1.
        pub place: Option<u32>,
    }
    pub struct Run {
        pub id: i64, pub project: String, pub profile: String, pub name: String, pub status: RunStatus,
        pub started: f64, pub ended: Option<f64>, pub engine: String,
        /// The settings in force, for comparing runs.
        pub settings: BTreeMap<String, String>,
        pub summary: RunSummary,
    }
    pub struct RunSummary {
        pub calls: u64, pub ok: u64, pub rejected: u64, pub errors: u64, pub cancelled: u64, pub truncated: u64,
        pub restarts: u32, pub prompt_tokens: u64, pub reused_tokens: u64, pub out_tokens: u64,
        pub tps_p50: Option<f64>, pub ttft_p50_ms: Option<f64>, pub ttft_p95_ms: Option<f64>,
        pub vram_peak_mib: Option<f64>, pub spill_peak_mib: Option<f64>,
        /// Rows whose token counts are not known. No sum, average or speed here has them in it.
        pub unknown_tokens: u64,
        pub by_model: Vec<ModelSummary>, pub warnings: Vec<RunEvent>, pub slowest: Vec<Call>,
    }
    pub struct ModelSummary {
        pub model: String, pub calls: u64, pub not_ok: u64, pub prompt_tokens: u64, pub reused_tokens: u64,
        pub out_tokens: u64, pub tps_p50: Option<f64>, pub ttft_p50_ms: Option<f64>, pub ttft_p95_ms: Option<f64>,
        pub draft_tokens: u64, pub draft_accepted: u64,
    }
    pub struct RunEvent { pub ts: f64, pub severity: Severity, pub kind: String, pub text: String }
    /// Plain-language problem, the numbers behind it, and what to try.
    pub struct Finding {
        /// Stable key such as `spill`, `slow_output`, `near_context`, `low_reuse`.
        pub id: String,
        pub severity: Severity, pub model: Option<String>, pub project: Option<String>,
        pub title: String, pub evidence: String, pub suggestion: String,
    }

    /// One chart line. `t` is unix seconds; a null `v` is a gap and must be drawn as one.
    pub struct Series { pub name: String, pub model: Option<String>, pub unit: String, pub points: Vec<Point> }
    pub struct Point { pub t: f64, pub v: Option<f64> }
    /// GET /api/history without `metric`: the last `seconds` of each loaded model.
    pub struct LiveHistory { pub ok: bool, pub now: f64, pub seconds: u32, pub models: BTreeMap<String, LiveModel> }
    /// One entry for each reading in every list, oldest first.
    pub struct LiveModel {
        pub t: Vec<f64>, pub tps: Vec<f64>, pub queued: Vec<u32>,
        /// One list for each slot: 0 idle, 1 reading, 2 writing.
        pub slots: Vec<Vec<u8>>,
    }
    /// GET /api/history with `metric`
    pub struct History { pub ok: bool, pub from: f64, pub to: f64, pub bucket_s: f64, pub series: Vec<Series> }
    /// GET /api/runs/compare
    pub struct Compare { pub ok: bool, pub a: Run, pub b: Run, pub rows: Vec<CompareRow>, pub notes: Vec<String> }
    pub struct CompareRow { pub label: String, pub a: Option<f64>, pub b: Option<f64>, pub unit: String, pub change_pct: Option<f64>, pub better: Option<String> }

    /// POST /api/fit
    pub struct Fit {
        pub ok: bool, pub error: Option<String>, pub models: Vec<FitModel>, pub total_mib: f64,
        pub card_mib: Option<f64>, pub other_used_mib: Option<f64>, pub margin_mib: f64,
        /// `fits`, `tight`, `spills` or `unknown`.
        pub verdict: String,
        pub text: String,
    }
    pub struct FitModel { pub id: String, pub model_mib: f64, pub context_mib: f64, pub compute_mib: f64, pub total_mib: f64, pub error: Option<String> }

    /// POST /api/probe
    pub struct Probe {
        pub ok: bool, pub error: Option<String>, pub model: String, pub tokens: Vec<ProbeToken>,
        pub mean_entropy: f64, pub text: String,
        /// Entropy over the returned candidates only, so a lower bound.
        pub top: u32,
    }
    pub struct ProbeToken { pub text: String, pub p: f64, pub entropy: f64, pub alternatives: Vec<Alternative> }
    pub struct Alternative { pub text: String, pub p: f64 }

    /// GET /api/bench
    pub struct Bench {
        pub id: i64, pub status: BenchStatus, pub project: String, pub profile: String, pub model: String,
        pub step: String, pub done: u32, pub total: u32, pub results: Vec<BenchResult>,
        /// Plain-language advice. "Keep the current settings" is a normal answer.
        pub advice: String, pub recommended: Option<BenchChange>, pub error: Option<String>,
        /// With `recommended`: the text to paste into the project's file, and where it goes.
        pub keep: Option<String>, pub keep_where: Option<String>,
    }
    pub struct BenchChange { pub setting: String, pub value: String }
    pub struct BenchResult {
        /// None for the baseline.
        pub change: Option<BenchChange>,
        pub samples: u32, pub tps: Option<f64>, pub tps_low: Option<f64>, pub tps_high: Option<f64>,
        pub ttft_ms: Option<f64>, pub total_tps: Option<f64>, pub vram_mib: Option<f64>, pub spill_mib: Option<f64>,
        /// Greedy output equal to the baseline's on every prompt. False means read the text before keeping it.
        pub same_output: Option<bool>,
        pub error: Option<String>,
    }
}

/// Every POST answers with at least this; extra keys depend on the path.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reply {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Set with HTTP 409: the same request with `"confirm": "<holder>"` will go ahead. `error` names who is disturbed.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub needs_confirm: bool,
    /// Set with `needs_confirm`: the id of the lease that `error` names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub holder: Option<String>,
}
