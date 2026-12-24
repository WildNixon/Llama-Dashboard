//! `dash.db`. All calls block; the owner runs them on one thread. WAL mode, so a crash loses at most the last second.
mod calls;
mod compare;
mod history;
mod runs;
mod samples;
mod schema;
pub use schema::FORM;
mod tally;

use anyhow::Context;
pub use calls::fnv;
use dash_types::*;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::cell::Cell;
use std::collections::HashMap;
use std::path::Path;

pub struct Store {
    db: Connection,
    /// The minute (unix time / 60) being filled now. It is read from the raw samples; every other one from its minute row.
    open_minute: Option<i64>,
    model_ids: HashMap<String, i64>,
    /// The sums of the run that goes on, with its id.
    tally: Cell<Option<(i64, tally::Tally)>>,
}

#[derive(Debug, Clone, Default)]
pub struct CallFilter {
    /// Newest this many; 0 means 200, and 5,000 is the most.
    pub n: u32,
    pub project: Option<String>,
    pub model: Option<String>,
    pub status: Option<CallStatus>,
    pub run: Option<i64>,
    /// Only calls that ended at this time or later, in unix seconds.
    pub since: Option<f64>,
    /// Only calls older than the call with this id.
    pub before: Option<i64>,
}

/// One reading, about once a second. `None` is "not known" and is stored as null.
#[derive(Debug, Clone, Default)]
pub struct Sample {
    pub ts: f64,
    pub run_id: Option<i64>,
    pub gpu_util: Option<f64>,
    pub gpu_temp: Option<f64>,
    pub vram_mib: Option<f64>,
    pub models: Vec<ModelSample>,
}

/// `tps` 0 means "not writing at that moment" and is left out of averages.
#[derive(Debug, Clone, Default)]
pub struct ModelSample {
    pub model: String,
    pub tps: Option<f64>,
    pub ctx_used: Option<u64>,
    pub n_ctx: Option<u64>,
    pub spill_mib: Option<f64>,
    pub vram_mib: Option<f64>,
    pub limit_pct: Option<f64>,
}

#[derive(Debug, Clone, Default)]
pub struct HistoryQuery {
    pub metric: String,
    pub from: f64,
    pub to: f64,
    pub model: Option<String>,
    pub run: Option<i64>,
    /// Most points wanted; 0 means 300.
    pub points: u32,
}

/// Names a log line for ever: which file (its first line's hash plus creation mark) and where in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LogKey {
    pub file: String,
    pub offset: u64,
}

/// Where the day of the last clean-up is kept, in unix seconds.
const CLEANED: &str = "cleaned";

impl Store {
    /// Creates or upgrades the file. Refuses a file from a newer version, unchanged.
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let db = schema::open(path)?;
        let mut store = Self {
            db,
            open_minute: None,
            model_ids: HashMap::new(),
            tally: Cell::default(),
        };
        store
            .resume_samples()
            .with_context(|| format!("Could not read the stored readings in {}", path.display()))?;
        Ok(store)
    }

    /// Small named values that outlive a restart: the log reader's place, the lease.
    pub fn get(&self, key: &str) -> anyhow::Result<Option<String>> {
        let mut q = self
            .db
            .prepare_cached("SELECT value FROM kept WHERE key = ?1")?;
        Ok(q.query_row([key], |r| r.get(0)).optional()?)
    }

    pub fn set(&mut self, key: &str, value: Option<&str>) -> anyhow::Result<()> {
        write_value(&self.db, key, value)
    }

    /// Deletes what is older than `keep_s` and returns the time before which everything went.
    ///
    /// The age is not taken from the clock alone, because a clock that jumps ahead would make everything old. It is
    /// counted from the newest row, and from one clean-up to the next that moves on by a day at most. After a long
    /// break some history therefore stays a little longer than asked.
    pub fn delete_old(&mut self, now: f64, keep_s: f64) -> anyhow::Result<f64> {
        let mut today = self.newest()?.map_or(now, |t| t.min(now));
        if let Some(last) = self.last_clean_up()? {
            today = today.min(last + 86_400.0);
        }
        self.set(CLEANED, Some(&today.to_string()))?;
        let before = today - keep_s;
        self.delete_older_than(before)?;
        Ok(before)
    }

    /// Call at the start, before anything new is written: the first clean-up of all has only the rows to go by.
    pub fn note_newest(&mut self) -> anyhow::Result<()> {
        if self.last_clean_up()?.is_none()
            && let Some(t) = self.newest()?
        {
            self.set(CLEANED, Some(&t.to_string()))?;
        }
        Ok(())
    }

    fn last_clean_up(&self) -> anyhow::Result<Option<f64>> {
        Ok(self.get(CLEANED)?.and_then(|t| t.parse().ok()))
    }

    /// When the last call or reading was stored.
    fn newest(&self) -> anyhow::Result<Option<f64>> {
        let sql = "SELECT max(t) FROM (SELECT max(ts) AS t FROM calls UNION ALL SELECT max(ms) / 1000.0 FROM samples)";
        Ok(self.db.query_row(sql, [], |r| r.get(0))?)
    }

    /// Deletes calls, readings, runs and events older than `ts`. A run that is still open or ended later keeps all of its rows, so its summary stays true.
    pub fn delete_older_than(&mut self, ts: f64) -> anyhow::Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "DELETE FROM events WHERE run_id IN (SELECT id FROM runs WHERE ended < ?1)",
            [ts],
        )?;
        tx.execute("DELETE FROM runs WHERE ended < ?1", [ts])?;
        tx.execute(
            "DELETE FROM calls WHERE ts < ?1 AND (run_id IS NULL OR run_id NOT IN (SELECT id FROM runs))",
            [ts],
        )?;
        let minute = (ts / 60.0).floor() as i64;
        // Its raw readings are about to go, so its row has to be made now.
        let closed = self.open_minute.filter(|open| *open < minute);
        if let Some(open) = closed {
            samples::fold(&tx, open)?;
        }
        for table in ["minutes", "model_minutes"] {
            tx.execute(
                &format!(
                    "DELETE FROM {table} WHERE minute < ?1 AND run_id NOT IN (SELECT id FROM runs)"
                ),
                [minute],
            )?;
        }
        for table in ["samples", "model_samples"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE ms < ?1"),
                [minute * 60_000],
            )?;
        }
        tx.commit()?;
        if closed.is_some() {
            self.open_minute = None;
        }
        Ok(())
    }
}

fn write_value(db: &Connection, key: &str, value: Option<&str>) -> anyhow::Result<()> {
    match value {
        Some(v) => db
            .prepare_cached("INSERT OR REPLACE INTO kept(key, value) VALUES(?1, ?2)")?
            .execute(params![key, v])?,
        None => db
            .prepare_cached("DELETE FROM kept WHERE key = ?1")?
            .execute([key])?,
    };
    Ok(())
}

/// The JSON word of an enum such as `CallStatus`.
fn word<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(serde_json::Value::String(s)) => s,
        _ => String::new(),
    }
}

fn from_word<T: DeserializeOwned + Default>(s: String) -> T {
    serde_json::from_value(serde_json::Value::String(s)).unwrap_or_default()
}
