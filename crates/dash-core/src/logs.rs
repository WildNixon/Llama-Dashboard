//! Follows `logs/llama-server.log` and stores each finished call once.
//!
//! The place reached is saved in the same transaction as the calls, so a crash neither loses nor repeats one. A file is
//! named by its first line and a number that goes up whenever we rotate or find it cut short.
use crate::{app::App, server::NOT_OUR_LOG, util};
use dash_data::store::LogKey;
use dash_engine::log::{LogCall, LogEvent, LogParser};
use dash_types::*;
use serde::{Deserialize, Serialize};
use std::{
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

const PLACE: &str = "log_place";
const CHUNK: usize = 1 << 20;
/// How often the place is saved when no calls come.
const SAVE_EVERY_S: f64 = 10.0;
/// The log's clock may differ from the PC's by this much: the old dashboard's start line has whole seconds.
const DRIFT_S: f64 = 2.0;

pub struct LogReader {
    path: PathBuf,
    /// Size and time of the file when it had been read to its end.
    mark: Option<(u64, Option<SystemTime>)>,
    parser: LogParser,
    /// Next byte to read.
    pos: u64,
    /// First line of the file being read, hashed. Empty until there is one.
    file: String,
    number: u64,
    last_pass: f64,
    saved_at: f64,
    saved_pos: u64,
    /// Calls that ended before this were imported from the old dashboard's list.
    skip_before: f64,
}

#[derive(Serialize, Deserialize)]
struct Place {
    file: String,
    number: u64,
    parser: serde_json::Value,
}

impl LogReader {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            mark: None,
            parser: LogParser::new(0),
            pos: 0,
            file: String::new(),
            number: 0,
            last_pass: 0.0,
            saved_at: 0.0,
            saved_pos: 0,
            skip_before: 0.0,
        }
    }

    fn restart(&mut self, file: String) {
        self.parser = LogParser::new(0);
        self.pos = 0;
        self.file = file;
        self.number += 1;
    }

    fn place(&self) -> String {
        let p = Place {
            file: self.file.clone(),
            number: self.number,
            parser: self.parser.save(),
        };
        serde_json::to_string(&p).unwrap_or_default()
    }

    fn key(&self, offset: u64) -> LogKey {
        LogKey {
            file: format!("{}:{}", self.file, self.number),
            offset,
        }
    }
}

/// The first line with anything in it, hashed. None while the file has no whole line.
fn first_line(path: &Path) -> std::io::Result<Option<String>> {
    let mut head = vec![];
    std::fs::File::open(path)?
        .take(8192)
        .read_to_end(&mut head)?;
    let mut lines: Vec<&[u8]> = head.split(|b| *b == b'\n').collect();
    let last = lines.pop();
    let line = lines.into_iter().find(|l| !l.trim_ascii().is_empty());
    // A single line longer than what we read is still a name for the file.
    let line = line.or(last.filter(|_| head.len() == 8192));
    Ok(line.map(|l| util::hash(l.trim_ascii())))
}

fn read_chunk(path: &Path, from: u64) -> std::io::Result<Vec<u8>> {
    let mut f = std::fs::File::open(path)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    f.take(CHUNK as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

impl App {
    /// First pass after launch: go on from where the last dashboard stopped reading.
    pub(crate) async fn open_log(&self) {
        let mut r = self.log_reader.lock().await;
        let place = match self.db.run(|s| s.get(PLACE)).await {
            Ok(p) => p,
            Err(e) => {
                self.store_failed(&format!("{e:#}"));
                None
            }
        };
        let place = place.and_then(|t| serde_json::from_str::<Place>(&t).ok());
        let place = place.and_then(|p| {
            LogParser::restore(&p.parser)
                .ok()
                .map(|q| (p.file, p.number, q))
        });
        if let Some((file, number, parser)) = place {
            r.pos = parser.resume_offset();
            (r.file, r.number, r.parser) = (file, number, parser);
            let now_first = first_line(&r.path).ok().flatten();
            let old = r.path.with_extension("log.old");
            if now_first.as_ref() != Some(&r.file)
                && first_line(&old).ok().flatten().as_ref() == Some(&r.file)
            {
                // Another dashboard rotated the log while we were away. Finish the old file first.
                let current = std::mem::replace(&mut r.path, old);
                self.read_on(&mut r).await;
                r.path = current;
            }
        } else {
            let last = self.live().calls.back().map(|c| c.ts);
            r.skip_before = last.unwrap_or(0.0);
        }
        self.pass(&mut r).await;
        r.skip_before = 0.0;
    }

    pub(crate) async fn log_pass(&self) {
        let mut r = self.log_reader.lock().await;
        self.pass(&mut r).await;
    }

    async fn pass(&self, r: &mut LogReader) {
        let problem = match self.catch_up(r).await {
            Err(e) if self.live().phase == Phase::Running => Some(format!(
                "{} cannot be read ({e}). Calls come from the server's counters, and calls close together may be merged.",
                r.path.display()
            )),
            _ if !r.parser.format_known() => Some(
                "The llama-server log has a format this dashboard does not know. Calls come from the server's counters, \
                 and calls close together may be merged."
                    .to_string(),
            ),
            _ => None,
        };
        let mut l = self.live();
        l.log_problem = if l.foreign && l.phase == Phase::Running {
            Some(NOT_OUR_LOG.into())
        } else {
            problem
        };
        drop(l);
        self.match_gateway();
    }

    async fn catch_up(&self, r: &mut LogReader) -> std::io::Result<()> {
        let mark = util::mark(&r.path);
        if mark.is_some_and(|m| m.0 == r.pos) && mark == r.mark {
            self.read_all(r, util::now());
            return Ok(());
        }
        let file = match first_line(&r.path) {
            Ok(Some(f)) => f,
            Ok(None) => return Ok(()),
            // No server was ever started here.
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && r.file.is_empty() => {
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let size = std::fs::metadata(&r.path)?.len();
        if file != r.file || size < r.pos {
            r.restart(file);
        }
        self.read_on(r).await;
        // Taken before the reading: what was written since has changed it.
        r.mark = mark;
        Ok(())
    }

    /// Reads to the end of the file and stores what it finds.
    async fn read_on(&self, r: &mut LogReader) {
        let now = util::now();
        loop {
            let chunk = match read_chunk(&r.path, r.pos) {
                Ok(c) if !c.is_empty() => c,
                _ => break,
            };
            let before = r.parser.save();
            let events = r.parser.push(&chunk);
            r.pos += chunk.len() as u64;
            let mut rows = vec![];
            for e in events {
                match e {
                    LogEvent::Call(c) => {
                        let key = r.key(c.offset);
                        let call = self.call_from_log(c, r, now);
                        if call.ts > r.skip_before {
                            rows.push((call, key));
                        }
                    }
                    LogEvent::Progress {
                        model,
                        task,
                        progress,
                    } => self.live().prompt_read(model, task, progress),
                    LogEvent::ServerStart { .. } | LogEvent::Spawn { .. } => {}
                }
            }
            if !rows.is_empty() {
                let place = r.place();
                let sent = rows.clone();
                let stored = self
                    .db
                    .run(move |s| s.commit_calls(&sent, PLACE, &place))
                    .await;
                let stored = match stored {
                    Ok(ids) => Ok(ids.into_iter().map(Some).collect()),
                    Err(_) => self.store_what_can_be(&rows, r.place()).await,
                };
                match stored {
                    Ok(ids) => {
                        (r.saved_at, r.saved_pos) = (now, r.pos);
                        self.take_calls(
                            rows.into_iter()
                                .zip(ids)
                                .filter_map(|((c, _), id)| Some(Call { id: id?, ..c }))
                                .collect(),
                        );
                    }
                    Err(e) => {
                        // Read the same piece again next time, so nothing is lost while the disk is full.
                        self.store_failed(&format!("{e:#}"));
                        if let Ok(p) = LogParser::restore(&before) {
                            r.pos = p.resume_offset();
                            r.parser = p;
                        }
                        return;
                    }
                }
            }
            tokio::task::yield_now().await;
        }
        self.read_all(r, now);
    }

    /// Nothing is left to read at this moment.
    fn read_all(&self, r: &mut LogReader, now: f64) {
        if r.pos != r.saved_pos && now - r.saved_at > SAVE_EVERY_S {
            (r.saved_at, r.saved_pos) = (now, r.pos);
            let place = r.place();
            self.store(move |s| s.set(PLACE, Some(&place)));
        }
        r.last_pass = now;
    }

    /// After a failure: one row that can never be stored must not keep the reader at this place for ever.
    async fn store_what_can_be(
        &self,
        rows: &[(Call, LogKey)],
        place: String,
    ) -> anyhow::Result<Vec<Option<i64>>> {
        let rows = rows.to_vec();
        let (ids, refused) = self
            .db
            .run(move |s| s.commit_what_can_be(&rows, PLACE, &place))
            .await?;
        for why in refused {
            self.log(&format!(
                "One call in the server's log could not be stored and was left out: {why}"
            ));
        }
        Ok(ids)
    }

    fn call_from_log(&self, c: LogCall, r: &LogReader, now: f64) -> Call {
        let first = r.last_pass == 0.0;
        // The log's own time, whether the line is read at once or days later: so a call has one time, and calls of one
        // server keep their order.
        let ts = match c.ended {
            // Its clock can stand still while the PC sleeps. What we see now ended since our last look.
            Some(t) if !first && !(r.last_pass - DRIFT_S..=now + DRIFT_S).contains(&t) => {
                t.clamp(r.last_pass, now.max(r.last_pass))
            }
            Some(t) if first => t.min(now),
            Some(t) => t,
            None => now,
        };
        let (prompt_s, gen_s) = (c.prompt_ms / 1000.0, c.gen_ms / 1000.0);
        let l = self.live();
        let model = if c.model.is_empty() {
            let known = l
                .models
                .iter()
                .find(|m| m.port.is_some() && m.port == c.port);
            known.map(|m| m.id.clone()).unwrap_or_default()
        } else {
            c.model
        };
        let worked = c.prompt_tokens > 0 && c.status != CallStatus::Rejected;
        let call = Call {
            n_ctx: l.model(&model).and_then(|m| m.ctx),
            model,
            prompt_tokens: c.prompt_tokens,
            prompt_s: util::round(prompt_s, 3),
            out_tokens: c.out_tokens,
            gen_s: util::round(gen_s, 3),
            total_s: util::round(prompt_s + gen_s, 3),
            gen_tps: (gen_s > 0.0 && c.out_tokens > 0)
                .then(|| util::round(c.out_tokens as f64 / gen_s, 1)),
            task: Some(c.task),
            status: c.status,
            reason: c.reason,
            reused_tokens: c.reused_tokens,
            ttft_ms: worked.then_some(util::round(c.prompt_ms, 1)),
            draft_tokens: c.draft_tokens,
            draft_accepted: c.draft_accepted,
            source: CallSource::Log,
            caught_up: first && ts < self.booted,
            tokens_known: c.tokens_known,
            ..Call::default()
        };
        drop(l);
        self.credit(call, ts)
    }

    /// Fills in when a call ended and whose it was then.
    fn credit(&self, mut c: Call, ts: f64) -> Call {
        let l = self.live();
        c.ts = util::round(ts, 3);
        c.time = util::stamp(ts);
        c.engine = if l.engine.is_empty() {
            "default".into()
        } else {
            l.engine.clone()
        };
        match l.window_at(ts) {
            Some(w) => {
                c.run_id = Some(w.run);
                c.project = Some(w.project.clone());
                c.profile = Some(w.profile.clone());
            }
            None => c.profile = l.active().map(|a| a.name.clone()),
        }
        c
    }

    fn take_calls(&self, calls: Vec<Call>) {
        let last = calls.iter().map(|c| c.ts).fold(0.0, f64::max);
        let models: std::collections::BTreeSet<String> =
            calls.iter().map(|c| c.model.clone()).collect();
        {
            let mut l = self.live();
            calls.into_iter().for_each(|c| l.add_call(c));
        }
        self.book().heard(last);
        models.iter().for_each(|m| self.read_soon(m));
    }

    /// Before a server starts: read the old log to its end, rotate it when it is large, and write the start line that
    /// gives the new server's clock its date.
    pub(crate) async fn begin_log(&self) -> std::io::Result<()> {
        let mut r = self.log_reader.lock().await;
        let _ = self.catch_up(&mut r).await;
        let limit = (self.cfg.log_max_mb.max(0.0) * 1e6) as u64;
        if std::fs::metadata(&r.path).is_ok_and(|m| m.len() > limit) {
            // On failure, for example when a closing process still holds the file, it simply grows on.
            match std::fs::rename(&r.path, r.path.with_extension("log.old")) {
                Ok(()) => r.restart(String::new()),
                Err(e) => self.log(&format!("llama-server.log could not be rotated: {e}")),
            }
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&r.path)?;
        // To the millisecond: every call gets its time from this line, and its run from its time.
        let now = util::now();
        let ms = ((now - now.floor()) * 1000.0) as u32;
        let line = format!(
            "\n===== dashboard start {}.{ms:03} =====\n",
            util::stamp_spaced(now)
        );
        f.write_all(line.as_bytes())
    }

    /// Finished calls worked out from the server's counters, when its log cannot be read. Close calls are merged.
    pub(crate) fn counters(
        &self,
        key: &str,
        port: Option<u16>,
        new: &dash_engine::client::Metrics,
    ) {
        let call = {
            let l = self.live();
            if l.log_problem.is_none() || key.starts_with(crate::live::WATCH_KEY) {
                return;
            }
            let Some(old) = l
                .readings
                .get(key)
                .filter(|r| r.port == port)
                .and_then(|r| r.counters.as_ref())
            else {
                return;
            };
            let (p, ps) = (
                new.prompt_tokens - old.prompt_tokens,
                new.prompt_seconds - old.prompt_seconds,
            );
            let (o, os) = (
                new.out_tokens - old.out_tokens,
                new.out_seconds - old.out_seconds,
            );
            if o <= 0.0 || p < 0.0 || ps < 0.0 || os < 0.0 {
                return;
            }
            Call {
                model: key.into(),
                prompt_tokens: p as u64,
                prompt_s: util::round(ps, 3),
                out_tokens: o as u64,
                gen_s: util::round(os, 3),
                total_s: util::round(ps + os, 3),
                gen_tps: (os > 0.0).then(|| util::round(o / os, 1)),
                n_ctx: l.model(key).and_then(|m| m.ctx),
                source: CallSource::Counter,
                ..Call::default()
            }
        };
        let call = self.credit(call, util::now());
        let app = self.arc();
        tokio::spawn(async move {
            let row = call.clone();
            match app.db.run(move |s| s.add_call(&row, None)).await {
                Ok(id) => app.take_calls(vec![Call { id, ..call }]),
                Err(e) => app.store_failed(&format!("{e:#}")),
            }
        });
    }

    /// The old dashboard's calls, once, and the last calls for the page.
    pub(crate) async fn import_old_calls(&self) {
        let old = self.logs.join("calls.jsonl");
        if old.exists() {
            match self.db.run(move |s| s.import_calls(&old)).await {
                Ok(0) => {}
                Ok(n) => self.log(&format!("took over {n} calls from calls.jsonl")),
                Err(e) => self.log(&format!("calls.jsonl could not be taken over: {e:#}")),
            }
        }
        let n = crate::live::CALLS_KEPT as u32;
        let filter = dash_data::store::CallFilter {
            n,
            ..Default::default()
        };
        match self.db.run(move |s| s.calls(&filter)).await {
            Ok(calls) => {
                let mut l = self.live();
                calls.into_iter().for_each(|c| l.add_call(c));
            }
            Err(e) => self.store_failed(&format!("{e:#}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_named_by_its_first_whole_line() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("l");
        let name = |text: &str| {
            std::fs::write(&p, text).unwrap();
            first_line(&p).unwrap()
        };
        assert_eq!(name(""), None);
        assert_eq!(name("\nhalf"), None);
        let one = name("\n===== a =====\n");
        assert!(one.is_some());
        assert_eq!(name("\r\n===== a =====\r\nmore\n"), one);
        assert_ne!(name("===== b =====\n"), one);
    }
}
