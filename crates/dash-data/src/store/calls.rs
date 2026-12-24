//! Calls: adding, importing, reading.
use super::{CallFilter, LogKey, Store, from_word, tally::Tally, word, write_value};
use crate::stats;
use anyhow::{Context, anyhow, bail};
use dash_types::*;
use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter, types::Value};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

const COLUMNS: &str = "id, ts, time, model, profile, project, run_id, engine, task, status, reason, prompt_tokens, \
    prompt_s, out_tokens, gen_s, total_s, gen_tps, reused_tokens, n_ctx, ttft_ms, ttft_exact, draft_tokens, \
    draft_accepted, source, caught_up, tokens_known";

/// How far into `calls.jsonl` the import has got.
const IMPORTED: &str = "import/calls.jsonl";

impl Store {
    /// Old `calls.jsonl` rows, once. Returns how many were added; a second call adds none.
    ///
    /// Lines that cannot be read are skipped. A missing file is 0 rows. Rows the old program adds later are picked up
    /// by the next import.
    pub fn import_calls(&mut self, jsonl: &Path) -> anyhow::Result<u64> {
        let mut file = match std::fs::File::open(jsonl) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
            f => f.with_context(|| format!("Could not open {}", jsonl.display()))?,
        };
        let done: u64 = self
            .get(IMPORTED)?
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        // Shorter than last time: another file, so from the start. Rows seen before are known by their key.
        let start = if file.metadata()?.len() < done {
            0
        } else {
            done
        };
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)
            .with_context(|| format!("Could not read {}", jsonl.display()))?;

        let tx = self.db.transaction()?;
        let mut added = 0;
        let mut seen: HashMap<&[u8], u64> = HashMap::new();
        for line in bytes.split(|b| *b == b'\n') {
            let line = line.trim_ascii();
            let Some(call) = old_call(line) else { continue };
            let nth = seen.entry(line).or_default();
            let key = LogKey {
                file: "calls.jsonl".into(),
                offset: fnv(line.iter().chain(&nth.to_le_bytes())),
            };
            *nth += 1;
            added += u64::from(insert(&tx, &call, Some(&key))?.1);
        }
        write_value(
            &tx,
            IMPORTED,
            Some(&(start + bytes.len() as u64).to_string()),
        )?;
        tx.commit()?;
        Ok(added)
    }

    /// Adds a call and returns its id. The same `key` twice gives the first row's id and changes nothing.
    pub fn add_call(&mut self, call: &Call, key: Option<&LogKey>) -> anyhow::Result<i64> {
        let tx = self.db.transaction()?;
        let id = insert(&tx, call, key)?.0;
        tx.commit()?;
        Ok(id)
    }

    /// In one transaction: these calls, and this value. So a crash can neither lose nor repeat a call.
    pub fn commit_calls(
        &mut self,
        calls: &[(Call, LogKey)],
        key: &str,
        value: &str,
    ) -> anyhow::Result<Vec<i64>> {
        let tx = self.db.transaction()?;
        let mut ids = Vec::with_capacity(calls.len());
        for (call, at) in calls {
            ids.push(insert(&tx, call, Some(at))?.0);
        }
        write_value(&tx, key, Some(value))?;
        tx.commit()?;
        Ok(ids)
    }

    /// As `commit_calls`, but goes on without the rows that are at fault themselves: None in their place, and the
    /// reasons. Fails as a whole when the database is what does not work.
    pub fn commit_what_can_be(
        &mut self,
        calls: &[(Call, LogKey)],
        key: &str,
        value: &str,
    ) -> anyhow::Result<(Vec<Option<i64>>, Vec<String>)> {
        let tx = self.db.transaction()?;
        let (mut ids, mut refused) = (vec![], vec![]);
        for (call, at) in calls {
            let one = AssertUnwindSafe(|| insert(&tx, call, Some(at)));
            let done = catch_unwind(one)
                .unwrap_or_else(|_| Err(anyhow!("The program failed on this call.")));
            ids.push(match done {
                Ok((id, _)) => Some(id),
                Err(e) if fault_of_the_row(&e) => {
                    refused.push(format!("{e:#}"));
                    None
                }
                Err(e) => return Err(e),
            });
        }
        write_value(&tx, key, Some(value))?;
        tx.commit()?;
        Ok((ids, refused))
    }

    /// Adds what the gateway knows (project, first-token time) to the row the log made, found by model, task and time.
    pub fn enrich_call(&mut self, id: i64, project: &str, ttft_ms: f64) -> anyhow::Result<()> {
        let ttft = Some(ttft_ms).filter(|t| t.is_finite() && *t >= 0.0);
        // Out of its place, so that the sums are made anew should anything here fail.
        let tally = self.tally.take();
        let before = self.call(id)?;
        let n = self
            .db
            .prepare_cached(
                "UPDATE calls SET project = ?2, ttft_ms = coalesce(?3, ttft_ms), \
                 ttft_exact = CASE WHEN ?3 IS NULL THEN ttft_exact ELSE 1 END WHERE id = ?1",
            )?
            .execute(params![id, project, ttft])?;
        if n == 0 {
            bail!("There is no call {id}. It may have been deleted because of its age.");
        }
        if let (Some((run, mut tally)), Some(before), Some(now)) = (tally, before, self.call(id)?) {
            if now.run_id == Some(run) && id <= tally.last {
                tally.enriched(&before, &now);
            }
            self.tally.set(Some((run, tally)));
        }
        Ok(())
    }

    /// The newest `n` that match, oldest first.
    pub fn calls(&self, f: &CallFilter) -> anyhow::Result<Vec<Call>> {
        let mut wanted = Where::default();
        if let Some(v) = &f.project {
            wanted.add("project = ?", v.clone());
        }
        if let Some(v) = &f.model {
            wanted.add("model = ?", v.clone());
        }
        if let Some(v) = f.status {
            wanted.add("status = ?", word(&v));
        }
        if let Some(v) = f.run {
            wanted.add("run_id = ?", v);
        }
        if let Some(v) = f.since {
            wanted.add("ts >= ?", v);
        }
        if let Some(before) = f.before {
            // By time and not by id: calls that were caught up or imported got their ids later than they happened.
            let ts: Option<f64> = self
                .db
                .prepare_cached("SELECT ts FROM calls WHERE id = ?1")?
                .query_row([before], |r| r.get(0))
                .optional()?;
            match ts {
                Some(ts) => {
                    wanted.add("ts <= ?", ts);
                    wanted.add("(ts, id) < (?, ", ts);
                    wanted.extend("?)", before);
                }
                None => wanted.add("id < ?", before),
            }
        }
        let n = match f.n {
            0 => 200,
            n => n.min(5000),
        };
        let sql = format!(
            "SELECT {COLUMNS} FROM calls {} ORDER BY ts DESC, id DESC LIMIT {n}",
            wanted.sql()
        );
        let mut rows = self.read_calls(&sql, wanted.values)?;
        rows.reverse();
        Ok(rows)
    }

    /// (model, summary) over the last `days`, for the reuse report. Leaves out rows that cannot show reuse.
    pub fn reuse(&self, project: Option<&str>, days: f64) -> anyhow::Result<Vec<ModelSummary>> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let mut wanted = Where::default();
        wanted.add("ts >= ?", now - days.max(0.0) * 86_400.0);
        if let Some(p) = project {
            wanted.add("project = ?", p.to_string());
        }
        let sql = format!("SELECT {COLUMNS} FROM calls {} ORDER BY ts", wanted.sql());
        let calls = self.read_calls(&sql, wanted.values)?;
        let mut tally = Tally::default();
        let known = calls.iter().filter(|c| stats::knows_reuse(c));
        known.for_each(|c| tally.add(c));
        Ok(tally.by_model())
    }

    /// Median tokens per second of the model's last 200 good calls of 20 tokens or more.
    pub fn median_tps(&self, model: &str) -> anyhow::Result<Option<f64>> {
        let mut q = self.db.prepare_cached(
            "SELECT gen_tps FROM calls WHERE model = ?1 AND status = 'ok' AND tokens_known AND out_tokens >= ?2 AND gen_tps > 0 \
             ORDER BY ts DESC LIMIT 200",
        )?;
        let v = q
            .query_map(params![model, stats::STEADY_TOKENS as i64], |r| r.get(0))?
            .collect::<Result<Vec<f64>, _>>()?;
        Ok(stats::percentile(&v, 50.0))
    }

    /// The calls of a run that were stored after the one with this id.
    pub(super) fn run_calls(&self, run: i64, after: i64) -> anyhow::Result<Vec<Call>> {
        // The + keeps SQLite from going through all calls of the run to find the new ones.
        let rest = match after {
            0 => "WHERE run_id = ?1 AND id > ?2 ORDER BY ts, id",
            _ => "WHERE +run_id = ?1 AND id > ?2 ORDER BY id",
        };
        let sql = format!("SELECT {COLUMNS} FROM calls {rest}");
        self.read_calls(&sql, vec![run.into(), after.into()])
    }

    fn call(&self, id: i64) -> anyhow::Result<Option<Call>> {
        let sql = format!("SELECT {COLUMNS} FROM calls WHERE id = ?");
        Ok(self.read_calls(&sql, vec![id.into()])?.pop())
    }

    fn read_calls(&self, sql: &str, values: Vec<Value>) -> anyhow::Result<Vec<Call>> {
        let mut q = self.db.prepare_cached(sql)?;
        let rows = q.query_map(params_from_iter(values), read)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}

/// Builds a WHERE clause from the filters that are set.
#[derive(Default)]
pub(super) struct Where {
    pub parts: Vec<String>,
    pub values: Vec<Value>,
}
impl Where {
    pub fn add(&mut self, part: &str, value: impl Into<Value>) {
        self.parts.push(part.into());
        self.values.push(value.into());
    }
    /// Adds a second value to the last condition.
    fn extend(&mut self, part: &str, value: impl Into<Value>) {
        if let Some(last) = self.parts.last_mut() {
            last.push_str(part);
            self.values.push(value.into());
        }
    }
    pub fn sql(&self) -> String {
        if self.parts.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", self.parts.join(" AND "))
        }
    }
}

/// Whether another row could still be stored after this error. A full disk or a missing table is no fault of the row.
fn fault_of_the_row(e: &anyhow::Error) -> bool {
    use rusqlite::{Error, ErrorCode::*};
    match e.downcast_ref::<Error>() {
        Some(Error::SqliteFailure(f, _)) => {
            matches!(f.code, ConstraintViolation | TypeMismatch | TooBig)
        }
        Some(Error::SqlInputError { .. }) => false,
        _ => true,
    }
}

/// The row's id, and whether it is new.
fn insert(db: &Connection, c: &Call, key: Option<&LogKey>) -> anyhow::Result<(i64, bool)> {
    if let Some(k) = key {
        let old = db
            .prepare_cached("SELECT id FROM calls WHERE log_file = ?1 AND log_offset = ?2")?
            .query_row(params![k.file, k.offset as i64], |r| r.get(0))
            .optional()?;
        if let Some(id) = old {
            return Ok((id, false));
        }
    }
    if !c.ts.is_finite() {
        bail!(
            "A call to {} has no usable end time, so it was not stored.",
            c.model
        );
    }
    let sql = format!(
        "INSERT INTO calls({}, log_file, log_offset) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,\
         ?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27)",
        COLUMNS.trim_start_matches("id, ")
    );
    let tokens = |n: Option<u64>| n.map(|n| n as i64);
    let number = |n: Option<f64>| n.filter(|n| n.is_finite());
    let seconds = |n: f64| if n.is_finite() { n } else { 0.0 };
    db.prepare_cached(&sql)?.execute(params![
        c.ts,
        c.time,
        c.model,
        c.profile,
        c.project,
        c.run_id,
        c.engine,
        c.task,
        word(&c.status),
        c.reason,
        c.prompt_tokens as i64,
        seconds(c.prompt_s),
        c.out_tokens as i64,
        seconds(c.gen_s),
        seconds(c.total_s),
        number(c.gen_tps),
        c.reused_tokens as i64,
        tokens(c.n_ctx),
        number(c.ttft_ms),
        c.ttft_exact,
        tokens(c.draft_tokens),
        tokens(c.draft_accepted),
        word(&c.source),
        c.caught_up,
        c.tokens_known,
        key.map(|k| k.file.as_str()),
        key.map(|k| k.offset as i64),
    ])?;
    Ok((db.last_insert_rowid(), true))
}

fn read(r: &Row) -> rusqlite::Result<Call> {
    let tokens = |i: usize| -> rusqlite::Result<u64> { Ok(r.get::<_, i64>(i)?.max(0) as u64) };
    let maybe = |i: usize| -> rusqlite::Result<Option<u64>> {
        Ok(r.get::<_, Option<i64>>(i)?.map(|n| n.max(0) as u64))
    };
    Ok(Call {
        id: r.get(0)?,
        ts: r.get(1)?,
        time: r.get(2)?,
        model: r.get(3)?,
        profile: r.get(4)?,
        project: r.get(5)?,
        run_id: r.get(6)?,
        engine: r.get(7)?,
        task: r.get(8)?,
        status: from_word(r.get(9)?),
        reason: r.get(10)?,
        prompt_tokens: tokens(11)?,
        prompt_s: r.get(12)?,
        out_tokens: tokens(13)?,
        gen_s: r.get(14)?,
        total_s: r.get(15)?,
        gen_tps: r.get(16)?,
        reused_tokens: tokens(17)?,
        cached_tokens: None,
        n_ctx: maybe(18)?,
        ttft_ms: r.get(19)?,
        ttft_exact: r.get(20)?,
        draft_tokens: maybe(21)?,
        draft_accepted: maybe(22)?,
        source: from_word(r.get(23)?),
        caught_up: r.get(24)?,
        tokens_known: r.get(25)?,
    }
    .with_cached())
}

/// A line launcher.py wrote, or `None` when it is not a usable call.
fn old_call(line: &[u8]) -> Option<Call> {
    let row: serde_json::Value = serde_json::from_slice(line).ok()?;
    let from_counters = row.get("source").is_none();
    let mut call: Call = serde_json::from_value(row).ok()?;
    if from_counters {
        // launcher.py watched counters once a second; its rows know nothing of reuse.
        call.source = CallSource::Counter;
    }
    if call.engine.is_empty() {
        call.engine = "default".into();
    }
    (call.ts > 0.0 && !call.model.is_empty()).then_some(call)
}

/// FNV-1a, 64 bits. Written out because the standard library's hash may change between Rust versions, and this one is
/// stored.
pub fn fnv<'a>(bytes: impl IntoIterator<Item = &'a u8>) -> u64 {
    bytes.into_iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}
