//! Runs, their events and their summaries.
use super::{Store, from_word, tally::Tally, word};
use anyhow::bail;
use dash_types::*;
use rusqlite::{Row, params};

const COLUMNS: &str = "id, project, profile, name, status, started, ended, engine, settings";

impl Store {
    pub fn start_run(&mut self, r: &Run) -> anyhow::Result<i64> {
        self.db.execute(
            "INSERT INTO runs(project, profile, name, status, started, ended, engine, settings) \
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                r.project,
                r.profile,
                r.name,
                word(&r.status),
                r.started,
                r.ended,
                r.engine,
                serde_json::to_string(&r.settings)?
            ],
        )?;
        Ok(self.db.last_insert_rowid())
    }

    /// Ending a run that is already over changes nothing.
    pub fn end_run(&mut self, id: i64, status: RunStatus, at: f64) -> anyhow::Result<()> {
        let n = self.db.execute(
            "UPDATE runs SET status = CASE WHEN ended IS NULL THEN ?2 ELSE status END, ended = coalesce(ended, ?3) \
             WHERE id = ?1",
            params![id, word(&status), at],
        )?;
        if n == 0 {
            bail!("{}", no_run(id));
        }
        Ok(())
    }

    pub fn add_event(&mut self, run: i64, e: &RunEvent) -> anyhow::Result<()> {
        let n = self.db.execute(
            "INSERT INTO events(run_id, ts, severity, kind, text) SELECT id, ?2, ?3, ?4, ?5 FROM runs WHERE id = ?1",
            params![run, e.ts, word(&e.severity), e.kind, e.text],
        )?;
        if n == 0 {
            bail!("{}", no_run(run));
        }
        Ok(())
    }

    /// With its summary worked out from the stored calls, samples and events.
    ///
    /// `warnings` holds the events of severity `warning` and `problem`; `restarts` counts events of kind `restart`.
    pub fn run(&self, id: i64) -> anyhow::Result<Option<Run>> {
        Ok(self.read_runs("WHERE id = ?1", params![id])?.pop())
    }

    /// Newest first. `n` 0 means 50, and 500 is the most.
    pub fn runs(&self, project: Option<&str>, n: u32) -> anyhow::Result<Vec<Run>> {
        let n = match n {
            0 => 50,
            n => n.min(500),
        };
        self.read_runs(
            "WHERE ?1 IS NULL OR project = ?1 ORDER BY started DESC, id DESC LIMIT ?2",
            params![project, n],
        )
    }

    /// Runs nobody has closed, oldest first.
    pub fn open_runs(&self) -> anyhow::Result<Vec<Run>> {
        self.read_runs("WHERE ended IS NULL ORDER BY started, id", [])
    }

    fn read_runs(&self, rest: &str, values: impl rusqlite::Params) -> anyhow::Result<Vec<Run>> {
        let mut q = self
            .db
            .prepare_cached(&format!("SELECT {COLUMNS} FROM runs {rest}"))?;
        let mut runs = q
            .query_map(values, read)?
            .collect::<Result<Vec<Run>, _>>()?;
        for run in &mut runs {
            run.summary = self.summary(run)?;
        }
        Ok(runs)
    }

    fn summary(&self, run: &Run) -> anyhow::Result<RunSummary> {
        let mut s = self.sums(run)?;
        let (vram, spill) = self.peaks(run)?;
        s.vram_peak_mib = vram;
        s.spill_peak_mib = spill;
        let mut q = self.db.prepare_cached(
            "SELECT ts, severity, kind, text FROM events WHERE run_id = ?1 ORDER BY ts, id",
        )?;
        let events = q.query_map([run.id], |r| {
            Ok(RunEvent {
                ts: r.get(0)?,
                severity: from_word(r.get(1)?),
                kind: r.get(2)?,
                text: r.get(3)?,
            })
        })?;
        for event in events {
            let event = event?;
            s.restarts += u32::from(event.kind == "restart");
            if event.severity != Severity::Info {
                s.warnings.push(event);
            }
        }
        Ok(s)
    }

    /// Of a run that goes on only the calls since the last time are read.
    fn sums(&self, run: &Run) -> anyhow::Result<RunSummary> {
        let kept = self.tally.take();
        if run.ended.is_some() {
            self.tally.set(kept.filter(|(id, _)| *id != run.id));
            let mut tally = Tally::default();
            self.run_calls(run.id, 0)?.iter().for_each(|c| tally.add(c));
            return Ok(tally.summary());
        }
        let (_, mut tally) = kept.filter(|(id, _)| *id == run.id).unwrap_or_default();
        let new = self.run_calls(run.id, tally.last)?;
        new.iter().for_each(|c| tally.add(c));
        let summary = tally.summary();
        self.tally.set(Some((run.id, tally)));
        Ok(summary)
    }

    /// Highest card memory and spill during the run.
    fn peaks(&self, run: &Run) -> anyhow::Result<(Option<f64>, Option<f64>)> {
        let first = (run.started / 60.0).floor() as i64;
        let last = run
            .ended
            .map_or(i64::MAX / 60_000 - 1, |t| (t / 60.0).ceil() as i64);
        let open = self.open_minute.unwrap_or(i64::MAX / 60_000 - 1);
        Ok(self
            .db
            .prepare_cached(
                "SELECT max(vram), max(spill) FROM ( \
                 SELECT vram, spill FROM minutes WHERE run_id = ?1 AND minute BETWEEN ?2 AND ?3 \
                 UNION ALL SELECT vram, spill FROM samples WHERE run_id = ?1 AND ms >= ?4 * 60000)",
            )?
            .query_row(params![run.id, first, last, open], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?)
    }
}

pub(super) fn no_run(id: i64) -> String {
    format!(
        "There is no run {id}. Choose one from the list of runs; old ones are deleted after a while."
    )
}

fn read(r: &Row) -> rusqlite::Result<Run> {
    Ok(Run {
        id: r.get(0)?,
        project: r.get(1)?,
        profile: r.get(2)?,
        name: r.get(3)?,
        status: from_word(r.get(4)?),
        started: r.get(5)?,
        ended: r.get(6)?,
        engine: r.get(7)?,
        settings: serde_json::from_str(&r.get::<_, String>(8)?).unwrap_or_default(),
        summary: RunSummary::default(),
    })
}
