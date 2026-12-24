//! Turns llama-server's log into finished calls. Pure: bytes in, events out.
//! Handles b9524 and b13681, router (`[port] ` prefix) and single-model output, CRLF, and lines split between reads.
//!
//! A call is known by its process and task number. It ends when its slot is released; what was said about the task
//! before that decides how. Calls that never get a slot end with the line that refuses or cancels them.
mod clock;
mod line;

use anyhow::{Context, Result};
use dash_types::CallStatus;
use line::Said;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Longer lines are skipped: nothing this reader needs is longer than a few hundred bytes.
const LONGEST_LINE: usize = 64 * 1024;
/// Task numbers remembered after their end, for the lines that llama-server still prints about them.
const REMEMBERED: usize = 512;
const NO_SLOT: i64 = -1;
/// Processes that have ended are forgotten beyond this many.
const KEPT_PORTS: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum LogEvent {
    /// `===== dashboard start YYYY-MM-DD HH:MM:SS.mmm =====`, written by us before each server start.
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
    /// Reading a long prompt. llama-server says so only after 3 s. `progress` is 0 to 1.
    Progress {
        model: String,
        task: i64,
        progress: f64,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LogCall {
    pub model: String,
    pub port: Option<u16>,
    pub slot: Option<i64>,
    pub task: i64,
    /// Unix seconds, from the start line plus the log's own clock.
    pub ended: Option<f64>,
    pub status: CallStatus,
    pub reason: Option<String>,
    /// New prompt tokens.
    pub prompt_tokens: u64,
    pub prompt_ms: f64,
    pub out_tokens: u64,
    pub gen_ms: f64,
    pub reused_tokens: u64,
    pub draft_tokens: Option<u64>,
    pub draft_accepted: Option<u64>,
    /// False when a call broke off: only the lines at the end of a whole answer say how its tokens split. The counts
    /// are then 0 and mean nothing.
    pub tokens_known: bool,
    /// Byte offset in the file just after the line that finished this call. With the file's identity this names the call for ever.
    /// When one line ends several calls, each further one is a byte lower, so that no two are the same.
    pub offset: u64,
}

impl Default for LogCall {
    fn default() -> Self {
        Self {
            model: String::new(),
            port: None,
            slot: None,
            task: 0,
            ended: None,
            status: CallStatus::Ok,
            reason: None,
            prompt_tokens: 0,
            prompt_ms: 0.0,
            out_tokens: 0,
            gen_ms: 0.0,
            reused_tokens: 0,
            draft_tokens: None,
            draft_accepted: None,
            tokens_known: true,
            offset: 0,
        }
    }
}

/// A call in a slot.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Running {
    slot: i64,
    copy: bool,
    prompt_tokens: u64,
    prompt_ms: f64,
    out_tokens: u64,
    gen_ms: f64,
    /// Both timings were printed, so the generation came to its end.
    timed: bool,
    draft: Option<(u64, u64)>,
    error: Option<String>,
    cancelled: bool,
}

/// One llama-server process that runs a model.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Process {
    model: String,
    /// Unix seconds at which its clock was 0.
    zero: Option<f64>,
    /// Its log was read from the beginning, so a task number not seen before is a new one.
    from_start: bool,
    told_to_exit: bool,
    ended: bool,
    running: BTreeMap<i64, Running>,
    done: BTreeSet<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Unix seconds at which the router's clock was 0.
    zero: Option<f64>,
    clock: f64,
    /// By port. 0 is a server without a router.
    processes: BTreeMap<u16, Process>,
    launched: u64,
    released: u64,
    unknown: u64,
}

#[derive(Debug, Default)]
pub struct LogParser {
    state: State,
    /// Where in the file the unfinished line starts.
    line_start: u64,
    line: Vec<u8>,
    /// Length of the unfinished line, also when it is too long to keep.
    line_length: u64,
    events: Vec<LogEvent>,
    calls_on_line: u64,
}

impl LogParser {
    /// `offset` is where in the file the first byte pushed will be.
    pub fn new(offset: u64) -> Self {
        let mut parser = LogParser {
            line_start: offset,
            ..Self::default()
        };
        if offset == 0 {
            parser.process(None).from_start = true;
        }
        parser
    }

    pub fn push(&mut self, bytes: &[u8]) -> Vec<LogEvent> {
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            self.line_length += piece.len() as u64;
            if self.line.len() <= LONGEST_LINE {
                let room = LONGEST_LINE + 1 - self.line.len();
                self.line.extend_from_slice(&piece[..piece.len().min(room)]);
            }
            if piece.ends_with(b"\n") {
                self.end_line();
            }
        }
        std::mem::take(&mut self.events)
    }

    /// Everything needed to go on later from `resume_offset`, as JSON: model of each port, clocks, calls half read.
    pub fn save(&self) -> serde_json::Value {
        serde_json::json!({"offset": self.line_start, "state": self.state})
    }

    pub fn restore(v: &serde_json::Value) -> Result<Self> {
        let offset = v["offset"]
            .as_u64()
            .context("the saved reading position has no offset")?;
        let state =
            State::deserialize(&v["state"]).context("the saved reading position is damaged")?;
        Ok(LogParser {
            state,
            line_start: offset,
            ..Self::default()
        })
    }

    /// Offset to read from next.
    pub fn resume_offset(&self) -> u64 {
        self.line_start
    }

    /// False once requests are clearly running but none of the known line shapes appear.
    pub fn format_known(&self) -> bool {
        let s = &self.state;
        s.released > 0 || (s.unknown < 5 && s.launched < 300)
    }

    fn end_line(&mut self) {
        self.line_start += self.line_length;
        self.line_length = 0;
        self.calls_on_line = 0;
        let line = std::mem::take(&mut self.line);
        if line.len() <= LONGEST_LINE {
            let text = String::from_utf8_lossy(&line);
            let text = without_colours(text.trim_end());
            self.read(&text);
        }
        // Keeps the memory for the next line.
        self.line = line;
        self.line.clear();
    }

    fn process(&mut self, port: Option<u16>) -> &mut Process {
        self.state.processes.entry(port.unwrap_or(0)).or_default()
    }

    fn read(&mut self, text: &str) {
        let line = line::split(text);
        let said = line::read(&line);
        let port = line.port;
        if let (None, Some(clock)) = (port, line.clock) {
            // Lines of several threads can be a little out of order; more than that is another server start.
            if clock + 5.0 < self.state.clock {
                self.end_all("llama-server was started again while this call was running");
                self.state.zero = None;
            }
            self.state.clock = clock;
        }
        match said {
            Said::Start(when) => {
                self.end_all("llama-server stopped while this call was running");
                self.state.zero = clock::unix(when);
                self.state.clock = 0.0;
                self.state.processes.clear();
                self.process(None).from_start = true;
                if let Some(at) = self.state.zero {
                    self.events.push(LogEvent::ServerStart { at });
                }
            }
            Said::Spawn { model, port } => self.spawned(model, port),
            Said::Exited { model, status } => {
                if let Some(port) = self.port_of(model) {
                    let now = self.now(None, None);
                    self.end_process(
                        port,
                        now,
                        &format!("the model's process ended (exit code {status})"),
                    );
                }
            }
            Said::Named { model, port } => {
                let process = self.process(Some(port));
                if process.model.is_empty() {
                    process.model = model.to_string();
                }
            }
            Said::LoadingFile(path) => self.loading(port, line::stem(path)),
            Said::ExitCommand => self.process(port).told_to_exit = true,
            Said::Unknown => self.state.unknown += 1,
            Said::Other => {}
            about_a_task => self.task(port, line.clock, about_a_task),
        }
    }

    /// The running process of a model. A single one whose start was not read must be the one meant, and gets the name.
    fn port_of(&mut self, model: &str) -> Option<u16> {
        let processes = &mut self.state.processes;
        if let Some((port, _)) = processes.iter().find(|(_, p)| !p.ended && p.model == model) {
            return Some(*port);
        }
        let mut nameless: Vec<_> = processes
            .iter_mut()
            .filter(|(port, p)| **port != 0 && !p.ended && p.model.is_empty())
            .collect();
        let [(port, process)] = nameless.as_mut_slice() else {
            return None;
        };
        process.model = model.to_string();
        Some(**port)
    }

    fn spawned(&mut self, model: &str, port: u16) {
        let now = self.now(None, None);
        // The same port again: the old process is gone, whether or not the log said so.
        self.end_process(port, now, "the model's process ended");
        let processes = &mut self.state.processes;
        if processes.len() > KEPT_PORTS {
            processes.retain(|_, p| !p.ended);
        }
        let process = Process {
            model: model.to_string(),
            zero: now,
            from_start: true,
            ..Process::default()
        };
        processes.insert(port, process);
        self.events.push(LogEvent::Spawn {
            model: model.to_string(),
            port,
            at: now,
        });
    }

    /// The model's file, for a server without a router or one whose start was not read.
    fn loading(&mut self, port: Option<u16>, name: &str) {
        if port.is_none() {
            let now = self.now(None, None);
            self.end_process(
                0,
                now,
                "llama-server was started again while this call was running",
            );
            let zero = self.state.zero;
            *self.process(None) = Process {
                zero,
                from_start: true,
                ..Process::default()
            };
        }
        let process = self.process(port);
        if process.model.is_empty() {
            process.model = name.to_string();
        }
    }

    /// Unix time of a line.
    fn now(&self, port: Option<u16>, clock: Option<f64>) -> Option<f64> {
        match port {
            None => Some(self.state.zero? + clock.unwrap_or(self.state.clock)),
            Some(port) => Some(self.state.processes.get(&port)?.zero? + clock?),
        }
    }

    fn task(&mut self, port: Option<u16>, clock: Option<f64>, said: Said) {
        let now = self.now(port, clock);
        let process = self.state.processes.entry(port.unwrap_or(0)).or_default();
        match said {
            Said::Launched { slot, task, copy } => {
                self.state.launched += 1;
                if !process.done.contains(&task) {
                    process.running.insert(
                        task,
                        Running {
                            slot,
                            copy,
                            ..Running::default()
                        },
                    );
                }
            }
            Said::PromptTime { task, tokens, ms } => {
                if let Some(call) = process.running.get_mut(&task) {
                    (call.prompt_tokens, call.prompt_ms) = (tokens, ms);
                }
            }
            Said::OutputTime { task, tokens, ms } => {
                if let Some(call) = process.running.get_mut(&task) {
                    (call.out_tokens, call.gen_ms, call.timed) = (tokens, ms, true);
                }
            }
            Said::Draft {
                task,
                accepted,
                drafted,
            } => {
                if let Some(call) = process.running.get_mut(&task) {
                    call.draft = Some((drafted, accepted));
                }
            }
            Said::Reading {
                task,
                tokens,
                progress,
            } => {
                if let Some(call) = process.running.get_mut(&task) {
                    call.prompt_tokens = tokens;
                    let model = process.model.clone();
                    self.events.push(LogEvent::Progress {
                        model,
                        task,
                        progress,
                    });
                }
            }
            Said::Written { task, tokens } => {
                if let Some(call) = process.running.get_mut(&task) {
                    call.out_tokens = tokens;
                }
            }
            Said::Released {
                slot,
                task,
                held,
                full,
            } => {
                self.state.released += 1;
                // Without its first line the call began before this reader did.
                let call = process.running.remove(&task);
                if let Some(call) = call.or_else(|| (!process.from_start).then(Running::default)) {
                    self.finish(
                        port,
                        task,
                        now,
                        released(Running { slot, ..call }, held, full),
                    );
                }
            }
            Said::Failed { task, why } => match process.running.get_mut(&task) {
                Some(call) => call.error = Some(why.to_string()),
                None if about_a_slot_file(why) => {}
                None => {
                    // Refused before it got a slot, or its first line lies before the part that is read. The next lines tell.
                    let error = Some(why.to_string());
                    process.running.insert(
                        task,
                        Running {
                            slot: NO_SLOT,
                            error,
                            ..Running::default()
                        },
                    );
                }
            },
            Said::NotLaunched { task } => {
                if process
                    .running
                    .get(&task)
                    .is_none_or(|call| call.slot == NO_SLOT)
                {
                    let call = process.running.remove(&task);
                    self.refused(port, task, now, call.and_then(|c| c.error));
                }
            }
            Said::Cancel { task } => {
                let stopping = process.told_to_exit;
                if process
                    .running
                    .get(&task)
                    .is_some_and(|call| call.slot == NO_SLOT)
                {
                    if !process.from_start {
                        // It may have had a slot before this reader began. Then its release line follows and says more.
                        return;
                    }
                    let call = process.running.remove(&task);
                    return self.refused(port, task, now, call.and_then(|c| c.error));
                }
                match process.running.get_mut(&task) {
                    // When the process is told to exit it cancels what still runs. That is not the client's doing.
                    Some(call) => call.cancelled |= !stopping,
                    None if process.from_start => {
                        let (status, reason) = if stopping {
                            (
                                CallStatus::Error,
                                "the model was unloaded while this call waited",
                            )
                        } else {
                            (
                                CallStatus::Cancelled,
                                "the client went away while the call waited",
                            )
                        };
                        let call = LogCall {
                            status,
                            reason: Some(reason.into()),
                            ..LogCall::default()
                        };
                        self.finish(port, task, now, call);
                    }
                    None => {}
                }
            }
            _ => {}
        }
    }

    fn refused(&mut self, port: Option<u16>, task: i64, now: Option<f64>, why: Option<String>) {
        let call = LogCall {
            status: CallStatus::Rejected,
            reason: why.or(Some("the request could not be started".into())),
            ..LogCall::default()
        };
        self.finish(port, task, now, call);
    }

    /// Gives a call its identity and sends it out, once for each task.
    fn finish(&mut self, port: Option<u16>, task: i64, ended: Option<f64>, call: LogCall) {
        let offset = self.line_start.saturating_sub(self.calls_on_line);
        let process = self.process(port);
        if !process.done.insert(task) {
            return;
        }
        while process.done.len() > REMEMBERED {
            process.done.pop_first();
        }
        let model = process.model.clone();
        self.calls_on_line += 1;
        self.events.push(LogEvent::Call(LogCall {
            model,
            port,
            task,
            ended,
            offset,
            ..call
        }));
    }

    /// A process is gone: whatever it was doing has failed.
    fn end_process(&mut self, port: u16, now: Option<f64>, why: &str) {
        let Some(process) = self.state.processes.get_mut(&port) else {
            return;
        };
        process.ended = true;
        let unloaded = process.told_to_exit;
        for (task, call) in std::mem::take(&mut process.running) {
            let call = if call.timed || call.cancelled {
                released(call, 0, false)
            } else {
                let why = if unloaded {
                    "the model was unloaded while this call was running"
                } else {
                    why
                };
                let error = Some(call.error.clone().unwrap_or_else(|| why.to_string()));
                released(Running { error, ..call }, 0, false)
            };
            self.finish((port != 0).then_some(port), task, now, call);
        }
    }

    fn end_all(&mut self, why: &str) {
        let now = self.now(None, None);
        let ports: Vec<u16> = self.state.processes.keys().copied().collect();
        for port in ports {
            self.end_process(port, now, why);
        }
    }
}

/// How a call in a slot ended. `held` is the number of tokens the slot holds: prompt and output, without the last
/// output token, which was never fed back in.
fn released(call: Running, held: u64, full: bool) -> LogCall {
    let mut out = LogCall {
        slot: Some(call.slot).filter(|slot| *slot != NO_SLOT),
        prompt_tokens: call.prompt_tokens,
        prompt_ms: call.prompt_ms,
        out_tokens: call.out_tokens,
        gen_ms: call.gen_ms,
        draft_tokens: call.draft.map(|d| d.0),
        draft_accepted: call.draft.map(|d| d.1),
        ..LogCall::default()
    };
    if call.timed {
        // Complete numbers win: llama-server also prints `cancel task` after calls that came to their end.
        out.reused_tokens = (held + 1).saturating_sub(call.prompt_tokens + call.out_tokens);
        if full {
            out.status = CallStatus::Truncated;
            out.reason = Some("the context was full".into());
        }
    } else if let Some(why) = call.error {
        if is_refusal(&why) {
            (out.prompt_tokens, out.out_tokens) = (0, 0);
            out.status = CallStatus::Rejected;
        } else {
            out.status = CallStatus::Error;
        }
        out.reason = Some(why);
    } else if call.cancelled {
        out.status = CallStatus::Cancelled;
        out.reason = Some("the client went away".into());
    } else if call.copy {
        out.status = CallStatus::Error;
        out.reason = Some("the call it was a copy of failed".into());
    } else {
        // Embeddings and rankings print no timings.
        out.prompt_tokens = held;
    }
    if !call.timed && matches!(out.status, CallStatus::Error | CallStatus::Cancelled) {
        // What the log said on the way is only a lower bound, and usually nothing at all.
        out = LogCall {
            slot: out.slot,
            status: out.status,
            reason: out.reason,
            tokens_known: false,
            ..LogCall::default()
        };
    }
    out
}

/// llama-server's reasons for doing no work at all on a request that already had a slot.
fn is_refusal(why: &str) -> bool {
    [
        "exceeds the available context",
        "is too large to process",
        "is larger than the max context",
        "does not logits computation",
    ]
    .iter()
    .any(|part| why.contains(part))
}

/// Failures of /slots?action=save, restore and erase, which are not calls.
fn about_a_slot_file(why: &str) -> bool {
    [
        "Invalid slot ID",
        "Unable to restore slot",
        "Unable to save slot",
        "This feature is not supported by multimodal",
    ]
    .iter()
    .any(|start| why.starts_with(start))
}

fn without_colours(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("\x1b[") {
        return text.into();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("\x1b[") {
        out += before;
        rest = after.split_once('m').map_or("", |(_, r)| r);
    }
    (out + rest).into()
}
