//! Readings. Each finished minute is folded into one row at once, so long histories never touch the raw ones.
use super::{Sample, Store};
use rusqlite::{Connection, OptionalExtension, params};

/// Raw readings are kept this long.
const RAW_MS: i64 = 48 * 3600 * 1000;

impl Store {
    pub fn add_sample(&mut self, s: &Sample) -> anyhow::Result<()> {
        anyhow::ensure!(
            s.ts.is_finite(),
            "A reading without a time was not stored. Check the PC's clock."
        );
        let ms = (s.ts * 1000.0).round() as i64;
        let run = s.run_id.unwrap_or(0);
        let ids = s
            .models
            .iter()
            .map(|m| self.model_id(&m.model))
            .collect::<anyhow::Result<Vec<i64>>>()?;
        let minute = ms.div_euclid(60_000);
        let number = |n: Option<f64>| n.filter(|n| n.is_finite());

        let tx = self.db.transaction()?;
        let spill = s
            .models
            .iter()
            .filter_map(|m| number(m.spill_mib))
            .reduce(|a, b| a + b);
        tx.prepare_cached("INSERT OR REPLACE INTO samples(ms, run_id, util, temp, vram, spill) VALUES(?1,?2,?3,?4,?5,?6)")?
            .execute(params![
                ms,
                run,
                number(s.gpu_util),
                number(s.gpu_temp),
                number(s.vram_mib),
                spill
            ])?;
        for (m, id) in s.models.iter().zip(ids) {
            tx.prepare_cached(
                "INSERT OR REPLACE INTO model_samples(ms, model, run_id, tps, ctx_used, n_ctx, spill, vram, limit_pct) \
                 VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
            )?
            .execute(params![
                ms,
                id,
                run,
                number(m.tps),
                m.ctx_used.map(|n| n as i64),
                m.n_ctx.map(|n| n as i64),
                number(m.spill_mib),
                number(m.vram_mib),
                number(m.limit_pct)
            ])?;
        }
        if let Some(open) = self.open_minute.filter(|open| *open != minute) {
            fold(&tx, open)?;
            // Whole minutes only: a half-deleted one would be folded again as if it were complete.
            let oldest = (minute - RAW_MS / 60_000) * 60_000;
            tx.prepare_cached("DELETE FROM samples WHERE ms < ?1")?
                .execute([oldest])?;
            tx.prepare_cached("DELETE FROM model_samples WHERE ms < ?1")?
                .execute([oldest])?;
        }
        tx.commit()?;
        self.open_minute = Some(minute);
        Ok(())
    }

    /// Folds minutes the last program left unfolded.
    pub(super) fn resume_samples(&mut self) -> anyhow::Result<()> {
        let last: Option<i64> = self
            .db
            .query_row("SELECT max(ms) FROM samples", [], |r| r.get(0))?;
        let Some(last) = last else { return Ok(()) };
        let folded: i64 =
            self.db
                .query_row("SELECT coalesce(max(minute), 0) FROM minutes", [], |r| {
                    r.get(0)
                })?;
        let tx = self.db.transaction()?;
        let left = tx
            .prepare("SELECT DISTINCT ms / 60000 FROM samples WHERE ms >= ?1")?
            .query_map([folded * 60_000], |r| r.get(0))?
            .collect::<Result<Vec<i64>, _>>()?;
        for minute in left {
            fold(&tx, minute)?;
        }
        tx.commit()?;
        self.open_minute = Some(last.div_euclid(60_000));
        Ok(())
    }

    fn model_id(&mut self, name: &str) -> anyhow::Result<i64> {
        if let Some(id) = self.model_ids.get(name) {
            return Ok(*id);
        }
        let known = self.known_model(name)?;
        let id = match known {
            Some(id) => id,
            None => {
                self.db
                    .execute("INSERT INTO models(name) VALUES(?1)", [name])?;
                self.db.last_insert_rowid()
            }
        };
        self.model_ids.insert(name.into(), id);
        Ok(id)
    }

    pub(super) fn known_model(&self, name: &str) -> anyhow::Result<Option<i64>> {
        Ok(self
            .db
            .prepare_cached("SELECT id FROM models WHERE name = ?1")?
            .query_row([name], |r| r.get(0))
            .optional()?)
    }
}

/// Works out a minute's rows from its raw readings, replacing any made before. Memory, spill and context keep the
/// highest reading, because a short peak is what matters there; the rest are averages.
pub(super) fn fold(db: &Connection, minute: i64) -> anyhow::Result<()> {
    let (from, to) = (minute * 60_000, (minute + 1) * 60_000);
    db.prepare_cached(
        "INSERT OR REPLACE INTO minutes(minute, run_id, n, util, temp, vram, spill) \
         SELECT ?1, run_id, count(*), avg(util), avg(temp), max(vram), max(spill) \
         FROM samples WHERE ms >= ?2 AND ms < ?3 GROUP BY run_id",
    )?
    .execute(params![minute, from, to])?;
    db.prepare_cached(
        "INSERT OR REPLACE INTO model_minutes(minute, model, run_id, n, tps, tps_n, ctx_used, n_ctx, spill, vram, limit_pct) \
         SELECT ?1, model, run_id, count(*), avg(nullif(tps, 0)), count(nullif(tps, 0)), max(ctx_used), max(n_ctx), \
         max(spill), max(vram), avg(nullif(limit_pct, 0)) \
         FROM model_samples WHERE ms >= ?2 AND ms < ?3 GROUP BY model, run_id",
    )?
    .execute(params![minute, from, to])?;
    Ok(())
}
