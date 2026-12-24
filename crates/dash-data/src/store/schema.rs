//! Opening and upgrading the file.
use anyhow::{Context, bail};
use rusqlite::{Connection, OpenFlags};
use std::path::Path;
use std::time::Duration;

/// One entry per version, in order. Never edit a released entry: add another.
/// The form of the database that this program writes.
pub const FORM: usize = STEPS.len();

const STEPS: &[&str] = &["
CREATE TABLE calls(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  ts REAL NOT NULL, time TEXT NOT NULL, model TEXT NOT NULL, profile TEXT, project TEXT, run_id INTEGER,
  engine TEXT NOT NULL, task INTEGER, status TEXT NOT NULL, reason TEXT,
  prompt_tokens INTEGER NOT NULL, prompt_s REAL NOT NULL, out_tokens INTEGER NOT NULL, gen_s REAL NOT NULL,
  total_s REAL NOT NULL, gen_tps REAL, reused_tokens INTEGER NOT NULL, n_ctx INTEGER,
  ttft_ms REAL, ttft_exact INTEGER NOT NULL, draft_tokens INTEGER, draft_accepted INTEGER,
  source TEXT NOT NULL, caught_up INTEGER NOT NULL,
  log_file TEXT, log_offset INTEGER);
CREATE UNIQUE INDEX calls_key ON calls(log_file, log_offset) WHERE log_file IS NOT NULL;
CREATE INDEX calls_ts ON calls(ts);
CREATE INDEX calls_run ON calls(run_id, ts);
CREATE INDEX calls_model ON calls(model, ts);

CREATE TABLE runs(
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  project TEXT NOT NULL, profile TEXT NOT NULL, name TEXT NOT NULL, status TEXT NOT NULL,
  started REAL NOT NULL, ended REAL, engine TEXT NOT NULL, settings TEXT NOT NULL);
CREATE TABLE events(
  id INTEGER PRIMARY KEY, run_id INTEGER NOT NULL, ts REAL NOT NULL, severity TEXT NOT NULL,
  kind TEXT NOT NULL, text TEXT NOT NULL);
CREATE INDEX events_run ON events(run_id, ts);
CREATE TABLE kept(key TEXT PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;

-- Readings: one row a second for 48 hours, and one row a minute for as long as history is kept. Run 0 is no run.
CREATE TABLE models(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
CREATE TABLE samples(ms INTEGER PRIMARY KEY, run_id INTEGER NOT NULL, util REAL, temp REAL, vram REAL, spill REAL);
CREATE TABLE model_samples(
  ms INTEGER NOT NULL, model INTEGER NOT NULL, run_id INTEGER NOT NULL,
  tps REAL, ctx_used INTEGER, n_ctx INTEGER, spill REAL, vram REAL, limit_pct REAL,
  PRIMARY KEY(ms, model)) WITHOUT ROWID;
CREATE TABLE minutes(
  minute INTEGER NOT NULL, run_id INTEGER NOT NULL, n INTEGER NOT NULL,
  util REAL, temp REAL, vram REAL, spill REAL,
  PRIMARY KEY(minute, run_id)) WITHOUT ROWID;
CREATE TABLE model_minutes(
  minute INTEGER NOT NULL, model INTEGER NOT NULL, run_id INTEGER NOT NULL, n INTEGER NOT NULL,
  tps REAL, tps_n INTEGER NOT NULL, ctx_used INTEGER, n_ctx INTEGER, spill REAL, vram REAL, limit_pct REAL,
  PRIMARY KEY(minute, model, run_id)) WITHOUT ROWID;
", "
ALTER TABLE calls ADD COLUMN tokens_known INTEGER NOT NULL DEFAULT 1;
-- Calls that broke off were stored with 0 or with what the log had said so far. Those that never got a slot did use none.
UPDATE calls SET tokens_known = 0, prompt_tokens = 0, out_tokens = 0, reused_tokens = 0
  WHERE source = 'log' AND status IN ('cancelled', 'error') AND coalesce(reason, '') NOT LIKE '% waited';
"];

pub fn open(path: &Path) -> anyhow::Result<Connection> {
    // Looked at read-only first, so that a file we must refuse is not touched.
    if std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .with_context(|| cannot_open(path))?;
        db.busy_timeout(Duration::from_secs(5))?;
        check(version(&db).with_context(|| cannot_open(path))?, path)?;
    }
    let mut db = Connection::open(path).with_context(|| cannot_open(path))?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.pragma_update(None, "journal_mode", "WAL")
        .with_context(|| cannot_open(path))?;
    // Survives a crash of the program in full. Only a power cut can cost the last moments, and calls are then read
    // from the server log again, because their place in it is saved in the same transaction.
    db.pragma_update(None, "synchronous", "NORMAL")?;
    db.pragma_update(None, "journal_size_limit", 16 * 1024 * 1024)?;
    db.set_prepared_statement_cache_capacity(64);

    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let have = version(&tx)?;
    check(have, path)?;
    for step in &STEPS[have..] {
        tx.execute_batch(step).with_context(|| {
            format!("Could not prepare {}. It may belong to another program: move it away and start again", path.display())
        })?;
    }
    tx.pragma_update(None, "user_version", STEPS.len() as i64)?;
    tx.commit()?;
    Ok(db)
}

fn version(db: &Connection) -> rusqlite::Result<usize> {
    let v: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
    // A negative number is no version of ours; the largest one is refused as "newer".
    Ok(usize::try_from(v).unwrap_or(usize::MAX))
}

fn check(have: usize, path: &Path) -> anyhow::Result<()> {
    if have > STEPS.len() {
        bail!(
            "{} was made by a newer llama-dash (database version {have}, this program knows {}). \
             Use the newer program, or move the file away to start an empty history. The file was not changed.",
            path.display(),
            STEPS.len()
        );
    }
    Ok(())
}

fn cannot_open(path: &Path) -> String {
    format!(
        "Could not open the history file {}. Check that the folder can be written to; if the file is damaged, move it away and start again",
        path.display()
    )
}
