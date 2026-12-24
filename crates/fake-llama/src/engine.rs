//! Slots, the queue for them, and the work itself, which is only waiting.
use crate::{
    config::{Build, Config},
    ledger::{Entry, Ledger},
    log::{self, unix_now},
    reply::{Draft, Finished, Timings, Token},
    words,
};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicI64, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

/// Tokens read in one go, as llama-server's default batch.
const BATCH: u64 = 2048;
/// Below this share of common start a slot is not chosen for its content.
const SIMILAR: f64 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Work {
    #[default]
    Idle,
    Reading,
    Generating,
}

#[derive(Debug, Default)]
struct Slot {
    work: Work,
    task: Option<i64>,
    /// What the slot holds, prompt and output.
    held: Vec<String>,
    /// Tokens the slot holds or is reading now.
    n_held: u64,
    last_used: i64,
    prompt_done: u64,
    cached: u64,
    decoded: u64,
    n_predict: i64,
    sampling: Value,
}

#[derive(Debug, Default)]
struct Totals {
    prompt: u64,
    cached: u64,
    prompt_ms: f64,
    out: u64,
    out_ms: f64,
    decodes: u64,
    /// Slots at work, added up over the decodes.
    busy: u64,
    draft: u64,
    draft_accepted: u64,
    drafts: u64,
    most_held: u64,
}

struct State {
    slots: Vec<Slot>,
    queue: VecDeque<i64>,
    totals: Totals,
}

pub struct Engine {
    pub name: String,
    pub path: String,
    pub port: u16,
    pub n_ctx: u64,
    /// `--parallel` was not given: the slots share one pool.
    pub auto_slots: bool,
    /// `--spec-type` was given.
    pub drafts: bool,
    pub ready: AtomicBool,
    pub ledger: Arc<Ledger>,
    state: Mutex<State>,
    /// Counts up at every change of a slot or the queue.
    changed: watch::Sender<u64>,
    next_task: AtomicI64,
}

/// One generation asked for.
impl State {
    fn decoded(&mut self) {
        self.totals.decodes += 1;
        self.totals.busy += self.slots.iter().filter(|s| s.work != Work::Idle).count() as u64;
    }
}

pub struct Job {
    pub task: i64,
    pub index: usize,
    pub tokens: Vec<String>,
    pub n_predict: i64,
    /// The request's sampling settings, for `/slots`.
    pub sampling: Value,
    pub cache: bool,
    pub n_probs: usize,
    pub child: bool,
}

pub enum Event {
    /// The prompt, of this many tokens, has been read.
    Begin(u64),
    Token(Token, u64),
    Done(Box<Finished>),
    Failed {
        status: u16,
        kind: &'static str,
        message: String,
        /// Prompt size and context size, for a prompt that was too long.
        sizes: Option<(u64, u64)>,
    },
}

/// Set when the client has gone. Cloned into the work.
#[derive(Clone)]
pub struct Cancel(Arc<watch::Sender<bool>>);

impl Cancel {
    pub fn new() -> Self {
        Cancel(Arc::new(watch::Sender::new(false)))
    }

    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    fn is_set(&self) -> bool {
        *self.0.borrow()
    }

    async fn wait(&self) {
        // The sender lives as long as self, so this cannot fail.
        let _ = self.0.subscribe().wait_for(|set| *set).await;
    }

    /// False when cancelled before `at`.
    async fn sleep_until(&self, at: Instant) -> bool {
        tokio::select! {
            () = tokio::time::sleep_until(at) => !self.is_set(),
            () = self.wait() => false,
        }
    }
}

impl Engine {
    pub fn new(
        name: String,
        path: String,
        port: u16,
        n_ctx: u64,
        slots: Option<u64>,
        drafts: bool,
        ledger: Arc<Ledger>,
    ) -> Self {
        let n_slots = slots.unwrap_or(4).clamp(1, 256);
        let slot = || Slot {
            last_used: -1,
            ..Slot::default()
        };
        Engine {
            name,
            path,
            port,
            n_ctx: n_ctx / slots.unwrap_or(1).max(1),
            auto_slots: slots.is_none(),
            drafts,
            ready: AtomicBool::new(false),
            ledger,
            state: Mutex::new(State {
                slots: (0..n_slots).map(|_| slot()).collect(),
                queue: VecDeque::new(),
                totals: Totals::default(),
            }),
            changed: watch::Sender::new(0),
            next_task: AtomicI64::new(0),
        }
    }

    pub fn new_task(&self) -> i64 {
        self.next_task.fetch_add(1, Ordering::Relaxed)
    }

    pub fn n_slots(&self) -> usize {
        self.lock().slots.len()
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn notify(&self) {
        self.changed.send_modify(|n| *n += 1);
    }

    /// Does one job from queue to slot to ledger. Always sends `Done` or `Failed` last, unless cancelled.
    pub async fn run(self: Arc<Self>, job: Job, cancel: Cancel, tx: mpsc::UnboundedSender<Event>) {
        let mut entry = Entry {
            model: self.name.clone(),
            task: job.task,
            started: unix_now(),
            port: self.port,
            ..Entry::default()
        };
        self.ledger.started(entry.clone()).await;
        let Some(slot) = self.take_slot(&job, &cancel).await else {
            entry.status = "cancelled".into();
            self.ledger.ended(entry).await;
            return;
        };
        let last = self.work(&job, slot, &cancel, &tx, &mut entry).await;
        self.ledger.ended(entry).await;
        if let Some(event) = last {
            let _ = tx.send(event);
        }
    }

    /// Waits for a free slot, first come, first served. None when the client left first.
    async fn take_slot(&self, job: &Job, cancel: &Cancel) -> Option<usize> {
        let mut changes = self.changed.subscribe();
        self.lock().queue.push_back(job.task);
        loop {
            changes.borrow_and_update();
            if let Some(slot) = self.try_slot(job) {
                self.notify();
                return Some(slot);
            }
            tokio::select! {
                _ = changes.changed() => {}
                () = cancel.wait() => {
                    self.lock().queue.retain(|t| *t != job.task);
                    self.notify();
                    return None;
                }
            }
        }
    }

    fn try_slot(&self, job: &Job) -> Option<usize> {
        let build = Config::read().build;
        let mut state = self.lock();
        if state.queue.front() != Some(&job.task) {
            return None;
        }
        let free: Vec<usize> = (0..state.slots.len())
            .filter(|i| state.slots[*i].work == Work::Idle)
            .collect();
        let common = |i: &usize| common_start(&state.slots[*i].held, &job.tokens) as f64;
        let similar = free
            .iter()
            .map(|i| (*i, common(i) / job.tokens.len().max(1) as f64))
            .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
            .filter(|(_, share)| *share > SIMILAR);
        let id = match similar {
            Some((id, _)) => id,
            None => free.into_iter().min_by_key(|i| state.slots[*i].last_used)?,
        };
        let slot = &state.slots[id];
        let how = match (similar, build) {
            (Some((_, share)), _) => {
                let kept = common(&id) / slot.held.len().max(1) as f64;
                let name = if build == Build::B9524 {
                    "sim_best"
                } else {
                    "f_sim_best"
                };
                format!(
                    "selected slot by LCP similarity, {name} = {share:.3} (> {SIMILAR:.3} thold), f_keep = {kept:.3}"
                )
            }
            (None, Build::B9524) => format!("selected slot by LRU, t_last = {}", slot.last_used),
            (None, Build::B13681) => format!(
                "selected slot by LRU, n_tokens = {}, t_last = {}",
                slot.held.len(),
                slot.last_used
            ),
        };
        match build {
            Build::B9524 => {
                log::slot('I', "get_availabl", id, -1, &how);
                log::srv('I', "get_availabl", "updating prompt cache");
                log::srv('I', "get_availabl", "prompt cache update took 0.01 ms");
            }
            Build::B13681 => log::slot('I', "select", id, -1, &how),
        }
        let text = format!("processing task, is_child = {}", u8::from(job.child));
        log::slot('I', "launch_slot_", id, job.task, &text);
        state.queue.pop_front();
        let slot = &mut state.slots[id];
        slot.work = Work::Reading;
        slot.task = Some(job.task);
        slot.n_predict = job.n_predict;
        slot.sampling = job.sampling.clone();
        (slot.prompt_done, slot.cached, slot.decoded) = (0, 0, 0);
        slot.n_held = slot.held.len() as u64;
        Some(id)
    }

    /// Reads the prompt and generates. Fills in the ledger entry; the event returned goes to the client after it.
    async fn work(
        &self,
        job: &Job,
        slot: usize,
        cancel: &Cancel,
        tx: &mpsc::UnboundedSender<Event>,
        entry: &mut Entry,
    ) -> Option<Event> {
        let config = Config::read();
        let total = job.tokens.len() as u64;
        if total >= self.n_ctx {
            entry.status = "rejected".into();
            return Some(self.reject(job, slot, &config));
        }
        let reused = {
            let mut state = self.lock();
            let slot = &mut state.slots[slot];
            let common = common_start(&slot.held, &job.tokens) as u64;
            let reused = if job.cache { common.min(total - 1) } else { 0 };
            slot.held.truncate(reused as usize);
            (slot.cached, slot.n_held) = (reused, reused);
            state.totals.cached += reused;
            reused
        };
        entry.reused = reused;
        let mut timings = Timings {
            cached: reused,
            prompt_n: total - reused,
            ..Timings::default()
        };

        let start = Instant::now();
        let mut done = 0;
        while done < timings.prompt_n {
            let seconds = start.elapsed().as_secs_f64();
            if seconds >= 3.0 {
                let text = format!(
                    "prompt processing, n_tokens = {done:>6}, progress = {:.2}, t = {seconds:>6.2} s / {:.2} tokens per second",
                    (reused + done) as f64 / total as f64,
                    done as f64 / seconds
                );
                log::slot('I', "print_timing", slot, job.task, &text);
            }
            let step = BATCH.min(timings.prompt_n - done);
            {
                let mut state = self.lock();
                state.slots[slot].n_held = reused + done + step;
                state.decoded();
            }
            let at = start + Duration::from_secs_f64((done + step) as f64 / config.prompt_tps);
            if !cancel.sleep_until(at).await {
                entry.prompt = done;
                return self.cancelled(job, slot, reused + done, entry);
            }
            done += step;
            self.lock().slots[slot].prompt_done = done;
        }
        timings.prompt_ms = start.elapsed().as_secs_f64() * 1000.0;
        entry.prompt = done;
        {
            let mut state = self.lock();
            state.slots[slot].work = Work::Generating;
            state.slots[slot].held = job.tokens.clone();
            state.totals.prompt += done;
            state.totals.prompt_ms += timings.prompt_ms;
        }
        self.notify();
        if config.no_output.contains(&self.name) {
            entry.status = "error".into();
            return Some(self.fail(job, slot));
        }
        let _ = tx.send(Event::Begin(total));

        // The context holds the prompt and all output but the last token.
        let room = self.n_ctx - total;
        let wanted = match job.n_predict {
            n if n < 0 => room,
            n => (n as u64).max(1),
        };
        let n_out = wanted.min(room);
        let truncated = wanted >= room;
        let seed = words::hash(&job.tokens.join(" "));
        let mut tokens = Vec::new();
        // So that the speed each build reports is `gen_tps`: the newer one does not count the first token.
        let free = u64::from(config.build == Build::B13681);
        let start = Instant::now();
        let mut said = start;
        while (tokens.len() as u64) < n_out {
            let n = tokens.len() as u64;
            let at = Duration::from_secs_f64((n + 1).saturating_sub(free) as f64 / config.gen_tps);
            if !cancel.sleep_until(start + at).await {
                entry.out = n;
                return self.cancelled(job, slot, total + n.saturating_sub(1), entry);
            }
            let token = words::output(seed, n, job.n_probs);
            let n = n + 1;
            {
                let mut state = self.lock();
                state.slots[slot].held.push(token.text.trim().to_string());
                state.slots[slot].decoded = n;
                state.slots[slot].n_held = total + n - 1;
                state.decoded();
            }
            tokens.push(token.clone());
            let _ = tx.send(Event::Token(token, n));
            if n >= 100 && said.elapsed() >= Duration::from_secs(3) {
                said = Instant::now();
                self.log_speed(config.build, slot, job.task, n, start.elapsed());
            }
        }
        timings.out_n = n_out;
        // As in llama-server, never 0: at least a microsecond.
        timings.out_ms = (start.elapsed().as_secs_f64() * 1000.0).max(0.001);
        if n_out == 1 && free == 1 {
            timings.out_ms = 0.0;
        }
        timings.draft = Draft::plan(config.draft_accept, n_out);
        entry.out = n_out;
        entry.draft = timings.draft.map(|d| d.tokens);
        entry.draft_accepted = timings.draft.map(|d| d.accepted);
        entry.status = if truncated { "truncated" } else { "ok" }.into();
        self.log_timings(config.build, slot, job.task, &timings);
        let held = total + n_out - 1;
        {
            let mut state = self.lock();
            // The last token was never fed back in.
            state.slots[slot].held.truncate(held as usize);
            state.totals.out += n_out;
            state.totals.out_ms += timings.out_ms;
            state.totals.most_held = state.totals.most_held.max(held);
            if let Some(d) = &timings.draft {
                state.totals.draft += d.tokens;
                state.totals.draft_accepted += d.accepted;
                state.totals.drafts += d.batches;
            }
        }
        self.release(slot, job.task, held, truncated, config.build);
        Some(Event::Done(Box::new(Finished {
            index: job.index,
            slot,
            tokens,
            prompt: job.tokens.join(" "),
            prompt_total: total,
            held,
            truncated,
            timings,
        })))
    }

    fn reject(&self, job: &Job, slot: usize, config: &Config) -> Event {
        let total = job.tokens.len() as u64;
        let message = format!(
            "request ({total} tokens) exceeds the available context size ({} tokens), try increasing it",
            self.n_ctx
        );
        let text = format!("task id = {}, error: {message}", job.task);
        log::srv('E', "send_error", &text);
        let held = self.lock().slots[slot].held.len() as u64;
        self.release(slot, job.task, held, false, config.build);
        log::srv('W', "stop", &format!("cancel task, id_task = {}", job.task));
        Event::Failed {
            status: 400,
            kind: "exceed_context_size_error",
            message,
            sizes: Some((total, self.n_ctx)),
        }
    }

    fn fail(&self, job: &Job, slot: usize) -> Event {
        let message = "Compute error.";
        log::srv(
            'E',
            "update_slots",
            &format!("{message} i = 0, n_batch = {BATCH}, ret = -3"),
        );
        let text = format!("task id = {}, error: {message}", job.task);
        log::srv('E', "send_error", &text);
        self.release(
            slot,
            job.task,
            job.tokens.len() as u64,
            false,
            Config::read().build,
        );
        // llama-server empties the slot, as it cannot know how much was done.
        self.lock().slots[slot].held.clear();
        log::srv('W', "stop", &format!("cancel task, id_task = {}", job.task));
        Event::Failed {
            status: 500,
            kind: "server_error",
            message: message.into(),
            sizes: None,
        }
    }

    fn cancelled(&self, job: &Job, slot: usize, held: u64, entry: &mut Entry) -> Option<Event> {
        entry.status = "cancelled".into();
        {
            let mut state = self.lock();
            let slot = &mut state.slots[slot];
            if slot.work == Work::Reading {
                slot.held = job.tokens.clone();
            }
            slot.held.truncate(held as usize);
        }
        self.release(slot, job.task, held, false, Config::read().build);
        None
    }

    fn release(&self, slot: usize, task: i64, held: u64, truncated: bool, build: Build) {
        let text = format!(
            "stop processing: n_tokens = {held}, truncated = {}",
            u8::from(truncated)
        );
        log::slot('I', "release", slot, task, &text);
        let idle = {
            let mut state = self.lock();
            let slot = &mut state.slots[slot];
            slot.work = Work::Idle;
            slot.n_held = held;
            slot.last_used = log::clock_us() as i64;
            state.slots.iter().all(|s| s.work == Work::Idle)
        };
        if idle && build == Build::B9524 {
            log::srv('I', "update_slots", "all slots are idle");
        }
        self.notify();
    }

    fn log_speed(&self, build: Build, slot: usize, task: i64, n: u64, taken: Duration) {
        let tps = n as f64 / taken.as_secs_f64();
        let text = match build {
            Build::B9524 => format!("n_decoded = {n:>6}, tg = {tps:>6.2} t/s"),
            Build::B13681 => format!("n_gen = {n:>6}, tg = {tps:>6.2} t/s, tg_3s = {tps:>6.2} t/s"),
        };
        log::slot('I', "print_timing", slot, task, &text);
    }

    fn log_timings(&self, build: Build, slot: usize, task: i64, t: &Timings) {
        let say = |text: String| log::slot('I', "print_timing", slot, task, &text);
        let part = |name: &str, ms: f64, n: u64, (each, tps): (f64, f64)| {
            say(format!(
                "{name} = {ms:>10.2} ms / {n:>5} tokens ({each:>8.2} ms per token, {tps:>8.2} tokens per second)"
            ));
        };
        part("prompt eval time", t.prompt_ms, t.prompt_n, t.prompt_rate());
        part("       eval time", t.out_ms, t.out_n, t.out_rate(build));
        say(format!(
            "      total time = {:>10.2} ms / {:>5} tokens",
            t.prompt_ms + t.out_ms,
            t.prompt_n + t.out_n
        ));
        say(format!(
            "   graphs reused = {:>10}",
            t.out_n.saturating_sub(1)
        ));
        if build == Build::B13681 {
            say(format!(
                "  graph reallocs = {:>10}    / {:>5}        (same size) / (changed size)",
                0, 0
            ));
        }
        let Some(draft) = t.draft else { return };
        let share = draft.accepted as f64 / draft.tokens as f64;
        let mut text = format!(
            "draft acceptance = {share:.5} ({:>5} accepted / {:>5} generated)",
            draft.accepted, draft.tokens
        );
        if build == Build::B13681 {
            let mean = 1.0 + draft.accepted as f64 / draft.batches as f64;
            text += &format!(", mean len = {mean:>5.2}");
        }
        say(text);
        if build == Build::B9524 {
            log::line(
                'I',
                &format!(
                    "statistics        ngram-mod: #calls(b,g,a) =    1 {:>6} {:>6}, #gen drafts = {:>6}, #acc drafts = {:>5}, \
                     #gen tokens = {:>6}, #acc tokens = {:>5}, dur(b,g,a) = 0.036, 0.312, 0.009 ms",
                    t.out_n,
                    draft.batches,
                    draft.batches,
                    draft.batches,
                    draft.tokens,
                    draft.accepted
                ),
            );
        }
    }

    /// Waits while a prompt is being read, if the build answers only between batches.
    pub async fn wait_for_reading(&self) {
        let mut changes = self.changed.subscribe();
        loop {
            changes.borrow_and_update();
            let reading = self.lock().slots.iter().any(|s| s.work == Work::Reading);
            if !reading || !Config::read().slots_block {
                return;
            }
            let _ = tokio::time::timeout(Duration::from_millis(200), changes.changed()).await;
        }
    }

    pub fn slots(&self) -> Value {
        let Config {
            build,
            draft_accept,
            ..
        } = Config::read();
        let drafts = self.drafts || draft_accept > 0.0;
        let state = self.lock();
        let one = |(id, s): (usize, &Slot)| {
            let busy = s.work != Work::Idle;
            let mut out = json!({
                "id": id, "n_ctx": self.n_ctx, "speculative": drafts, "is_processing": busy,
            });
            if let Some(task) = s.task {
                // The newer build forgets the counts of a finished task but keeps what the slot holds.
                let keep = busy || build == Build::B9524;
                let or = |n: u64| if keep { n } else { 0 };
                let left = match (keep, s.n_predict) {
                    (true, n) if n >= 0 => n - s.decoded as i64,
                    _ => -1,
                };
                out["id_task"] = json!(task);
                out["n_prompt_tokens"] = json!(s.n_held);
                out["n_prompt_tokens_processed"] = json!(or(s.prompt_done));
                out["n_prompt_tokens_cache"] = json!(or(s.cached));
                out["params"] = s.sampling.clone();
                out["params"]["n_predict"] = json!(s.n_predict);
                out["params"]["max_tokens"] = json!(s.n_predict);
                out["next_token"] = json!([{
                    "has_next_token": busy, "has_new_line": false, "n_remain": left, "n_decoded": or(s.decoded),
                }]);
            }
            out
        };
        state.slots.iter().enumerate().map(one).collect()
    }

    pub fn metrics(&self) -> String {
        let build = Config::read().build;
        let state = self.lock();
        let t = &state.totals;
        let busy = state.slots.iter().filter(|s| s.work != Work::Idle).count();
        let rate = |n: u64, ms: f64| {
            if ms > 0.0 {
                n as f64 * 1000.0 / ms
            } else {
                0.0
            }
        };
        let mut out = String::new();
        let mut add = |name: &str, help: &str, kind: &str, value: f64| {
            out += &format!(
                "# HELP llamacpp:{name} {help}\n# TYPE llamacpp:{name} {kind}\nllamacpp:{name} {value}\n"
            );
        };
        let new = build == Build::B13681;
        let count = "counter";
        add(
            "prompt_tokens_total",
            "Number of prompt tokens processed.",
            count,
            t.prompt as f64,
        );
        if new {
            add(
                "prompt_tokens_cached_total",
                "Number of prompt tokens reused from the cache",
                count,
                t.cached as f64,
            );
        }
        add(
            "prompt_seconds_total",
            "Prompt process time",
            count,
            t.prompt_ms / 1000.0,
        );
        add(
            "tokens_predicted_total",
            "Number of generation tokens processed.",
            count,
            t.out as f64,
        );
        add(
            "tokens_predicted_seconds_total",
            "Predict process time",
            count,
            t.out_ms / 1000.0,
        );
        add(
            "n_decode_total",
            "Total number of llama_decode() calls",
            count,
            t.decodes as f64,
        );
        add(
            "n_tokens_max",
            "Largest observed n_tokens.",
            count,
            t.most_held as f64,
        );
        if new {
            let counts = [
                ("draft_tokens", "Number of drafted tokens.", t.draft),
                (
                    "accepted_tokens",
                    "Number of drafted tokens accepted.",
                    t.draft_accepted,
                ),
                ("drafts", "Number of drafts.", t.drafts),
            ];
            for (name, help, n) in counts {
                add(
                    &format!("spec_decode_num_{name}_total"),
                    help,
                    count,
                    n as f64,
                );
            }
        }
        let gauge = "gauge";
        add(
            "prompt_tokens_seconds",
            "Average prompt throughput in tokens/s.",
            gauge,
            rate(t.prompt, t.prompt_ms),
        );
        add(
            "predicted_tokens_seconds",
            "Average generation throughput in tokens/s.",
            gauge,
            rate(t.out, t.out_ms),
        );
        add(
            "requests_processing",
            "Number of requests processing.",
            gauge,
            busy as f64,
        );
        add(
            "requests_deferred",
            "Number of requests deferred.",
            gauge,
            state.queue.len() as f64,
        );
        add(
            "n_busy_slots_per_decode",
            "Average number of busy slots per llama_decode() call",
            gauge,
            t.busy as f64 / t.decodes.max(1) as f64,
        );
        out
    }
}

fn common_start(a: &[String], b: &[String]) -> usize {
    a.iter().zip(b).take_while(|(x, y)| x == y).count()
}
