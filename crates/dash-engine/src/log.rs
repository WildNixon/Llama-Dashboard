//! Turns llama-server's log into finished calls. Pure: bytes in, events out.
//! Handles b9524 and b13681, router (`[port] ` prefix) and single-model output, CRLF, and lines split between reads.
use dash_types::CallStatus;

#[derive(Debug, Clone, PartialEq)]
pub enum LogEvent {
    /// `===== dashboard start YYYY-MM-DD HH:MM:SS =====`, written by us before each server start.
    ServerStart {
        at: f64,
    },
    /// A model process was started. `at` is unix seconds when known.
    Spawn {
        model: String,
        port: u16,
        at: Option<f64>,
    },
    Call(LogCall),
    /// Reading a long prompt (newer builds only). `progress` is 0 to 1.
    Progress {
        model: String,
        task: i64,
        progress: f64,
    },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogCall {
    pub model: String,
    pub port: Option<u16>,
    pub slot: Option<i64>,
    pub task: i64,
    /// Unix seconds, from the start line plus the log's own clock.
    pub ended: Option<f64>,
    pub status: CallStatus,
    pub reason: Option<String>,
    pub prompt_tokens: u64,
    pub prompt_ms: f64,
    pub out_tokens: u64,
    pub gen_ms: f64,
    pub reused_tokens: u64,
    pub draft_tokens: Option<u64>,
    pub draft_accepted: Option<u64>,
    /// Byte offset in the file just after the line that finished this call. With the file's identity this names the call for ever.
    pub offset: u64,
}

#[derive(Debug, Default)]
pub struct LogParser {}

impl LogParser {
    /// `offset` is where in the file the first byte pushed will be.
    pub fn new(offset: u64) -> Self {
        let _ = offset;
        todo!()
    }
    pub fn push(&mut self, bytes: &[u8]) -> Vec<LogEvent> {
        let _ = bytes;
        todo!()
    }
    /// Everything needed to go on later from `resume_offset`, as JSON: model of each port, clocks, calls half read.
    pub fn save(&self) -> serde_json::Value {
        todo!()
    }
    pub fn restore(v: &serde_json::Value) -> anyhow::Result<Self> {
        let _ = v;
        todo!()
    }
    /// Offset to read from next.
    pub fn resume_offset(&self) -> u64 {
        todo!()
    }
    /// False once requests are clearly running but none of the known line shapes appear.
    pub fn format_known(&self) -> bool {
        todo!()
    }
}
