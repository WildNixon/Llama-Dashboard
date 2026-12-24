//! Chart lines. Numbers about finished calls come from the calls; the rest from the readings.
use super::calls::Where;
use super::{HistoryQuery, Store, from_word};
use crate::stats;
use anyhow::bail;
use dash_types::*;
use rusqlite::{params, params_from_iter};
use std::collections::BTreeMap;

/// Readings come about once a second; a finer bucket would show gaps that are not there.
const FINEST_S: f64 = 2.0;

#[derive(Clone, Copy, PartialEq)]
enum Metric {
    Tps,
    PromptTps,
    Ttft(f64),
    Calls,
    /// One line for the card. Column of `samples` and `minutes`, and how to join readings.
    Card(&'static str, Join),
    /// One line for each model. Column of `model_samples` and `model_minutes`.
    Model(&'static str, Join),
}
#[derive(Clone, Copy, PartialEq)]
enum Join {
    Mean,
    /// A short peak matters more than the average.
    Highest,
}

fn metric(q: &HistoryQuery) -> anyhow::Result<(Metric, &'static str)> {
    Ok(match q.metric.as_str() {
        "tps" => (Metric::Tps, "tok/s"),
        "prompt_tps" => (Metric::PromptTps, "tok/s"),
        "ttft_p50" => (Metric::Ttft(50.0), "ms"),
        "ttft_p95" => (Metric::Ttft(95.0), "ms"),
        "calls" => (Metric::Calls, "calls"),
        "vram" if q.model.is_some() => (Metric::Model("vram", Join::Highest), "MiB"),
        "vram" => (Metric::Card("vram", Join::Highest), "MiB"),
        "spill" => (Metric::Model("spill", Join::Highest), "MiB"),
        "gpu_util" => (Metric::Card("util", Join::Mean), "%"),
        "gpu_temp" => (Metric::Card("temp", Join::Mean), "°C"),
        "ctx_used" => (Metric::Model("ctx_used", Join::Highest), "tokens"),
        "speed_limit_pct" => (Metric::Model("limit_pct", Join::Mean), "%"),
        other => bail!(
            "There is no history of \"{other}\". Use one of: tps, prompt_tps, ttft_p50, ttft_p95, vram, spill, \
             gpu_util, gpu_temp, ctx_used, calls, speed_limit_pct."
        ),
    })
}

struct Buckets {
    from: f64,
    to: f64,
    size: f64,
    count: usize,
}
impl Buckets {
    fn new(from: f64, to: f64, points: f64, finest: f64) -> Self {
        let size = ((to - from) / points).max(finest);
        let count = (((to - from) / size) - 1e-6).ceil().max(1.0) as usize;
        Self {
            from,
            to,
            size,
            count,
        }
    }
    fn index(&self, ts: f64) -> usize {
        (((ts - self.from) / self.size).max(0.0) as usize).min(self.count - 1)
    }
}

type Lines = BTreeMap<Option<String>, Vec<Option<f64>>>;

impl Store {
    /// Speeds and first-token times are the middle call of the bucket, prompt speed is tokens by seconds, memory and
    /// context the highest reading, the rest averages. Where no call ended, `tps` falls back to the live readings.
    ///
    /// Buckets are never finer than 2 s, nor finer than a minute when part of the range is older than 48 hours.
    pub fn history(&self, q: &HistoryQuery) -> anyhow::Result<History> {
        let (metric, unit) = metric(q)?;
        if !(q.from.is_finite() && q.to.is_finite() && q.to > q.from) {
            bail!(
                "The end of the history must be later than its start. Check \"from\" and \"to\"."
            );
        }
        let points = f64::from(match q.points {
            0 => 300,
            n => n.min(5000),
        });
        let mut b = Buckets::new(q.from, q.to, points, FINEST_S);
        let from_minutes = b.size >= 60.0 || self.raw_starts_after(q.from)?;
        if from_minutes {
            b = Buckets::new((q.from / 60.0).floor() * 60.0, q.to, points, 60.0);
        }

        let mut lines = Lines::new();
        match metric {
            Metric::Card(..) | Metric::Model(..) => {
                self.readings(q, metric, &b, from_minutes, &mut lines)?
            }
            Metric::Tps => {
                self.readings(
                    q,
                    Metric::Model("tps", Join::Mean),
                    &b,
                    from_minutes,
                    &mut lines,
                )?;
                self.call_lines(q, metric, &b, &mut lines)?;
            }
            _ => self.call_lines(q, metric, &b, &mut lines)?,
        }
        // A model that was asked for by name, and the card itself, always get their line, even if it is one long gap.
        if q.model.is_some() || matches!(metric, Metric::Card(..)) {
            line(&mut lines, q.model.clone(), &b);
        }
        let series = lines
            .into_iter()
            .map(|(model, values)| Series {
                name: q.metric.clone(),
                model,
                unit: unit.into(),
                points: values
                    .into_iter()
                    .enumerate()
                    .map(|(i, v)| Point {
                        t: b.from + i as f64 * b.size,
                        v,
                    })
                    .collect(),
            })
            .collect();
        Ok(History {
            ok: true,
            from: b.from,
            to: b.to,
            bucket_s: b.size,
            series,
        })
    }

    /// True when readings from `ts` on are only complete in the minute rows.
    fn raw_starts_after(&self, ts: f64) -> anyhow::Result<bool> {
        let raw: Option<i64> = self
            .db
            .query_row("SELECT min(ms) FROM samples", [], |r| r.get(0))?;
        let folded: Option<i64> =
            self.db
                .query_row("SELECT min(minute) FROM minutes", [], |r| r.get(0))?;
        Ok(match (raw, folded) {
            (Some(raw), Some(folded)) => {
                folded < raw.div_euclid(60_000) && ts < raw as f64 / 1000.0
            }
            (None, Some(_)) => true,
            _ => false,
        })
    }

    fn readings(
        &self,
        q: &HistoryQuery,
        metric: Metric,
        b: &Buckets,
        from_minutes: bool,
        lines: &mut Lines,
    ) -> anyhow::Result<()> {
        let (column, join, raw_table, minute_table, name) = match metric {
            Metric::Card(c, j) => (c, j, "samples", "minutes", "0"),
            Metric::Model(c, j) => (c, j, "model_samples", "model_minutes", "model"),
            _ => return Ok(()),
        };
        let mut filter = Where::default();
        if let Some(run) = q.run {
            filter.add("run_id = ?", run);
        }
        if let (Metric::Model(..), Some(m)) = (metric, &q.model) {
            let Some(id) = self.known_model(m)? else {
                return Ok(());
            };
            filter.add("model = ?", id);
        }
        // Each model's (sum, weight) or (highest, _), by bucket.
        let mut sums: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
        let mut take = |sql: &str, values: Vec<rusqlite::types::Value>| -> anyhow::Result<()> {
            let mut stmt = self.db.prepare_cached(sql)?;
            let mut rows = stmt.query(params_from_iter(values))?;
            while let Some(r) = rows.next()? {
                let Some(v) = r.get::<_, Option<f64>>(2)? else {
                    continue;
                };
                let weight: f64 = r.get(3)?;
                let line = sums
                    .entry(r.get(1)?)
                    .or_insert_with(|| vec![(0.0, 0.0); b.count]);
                let cell = &mut line[b.index(r.get::<_, i64>(0)? as f64 / 1000.0)];
                *cell = match join {
                    Join::Mean => (cell.0 + v * weight, cell.1 + weight),
                    Join::Highest if cell.1 > 0.0 => (cell.0.max(v), 1.0),
                    Join::Highest => (v, 1.0),
                };
            }
            Ok(())
        };

        let and = |first: &str| {
            let rest = filter.sql();
            format!("{first}{}", rest.replacen("WHERE", " AND", 1))
        };
        let with = |a: i64, z: i64| {
            let mut v = vec![a.into(), z.into()];
            v.extend(filter.values.iter().cloned());
            v
        };
        let value = if column == "tps" || column == "limit_pct" {
            format!("nullif({column}, 0)")
        } else {
            column.to_string()
        };
        let raw = and(&format!(
            "SELECT ms, {name}, CAST({value} AS REAL), 1.0 FROM {raw_table} WHERE ms >= ? AND ms <= ?"
        ));
        let (from_ms, to_ms) = ((b.from * 1000.0) as i64, (b.to * 1000.0) as i64);
        if !from_minutes {
            return {
                take(&raw, with(from_ms, to_ms))?;
                finish(self, sums, join, b, lines)
            };
        }
        // The open minute has no finished row yet, so it is read raw.
        let open = self.open_minute.unwrap_or(i64::MAX);
        let weight = if column == "tps" { "tps_n" } else { "n" };
        let folded = and(&format!(
            "SELECT minute * 60000, {name}, CAST({column} AS REAL), CAST({weight} AS REAL) FROM {minute_table} \
             WHERE minute >= ? AND minute <= ? AND minute <> {open}"
        ));
        take(
            &folded,
            with(from_ms.div_euclid(60_000), to_ms.div_euclid(60_000)),
        )?;
        if open != i64::MAX {
            let (a, z) = (open * 60_000, open * 60_000 + 59_999);
            take(&raw, with(a.max(from_ms), z.min(to_ms)))?;
        }
        finish(self, sums, join, b, lines)
    }

    fn call_lines(
        &self,
        q: &HistoryQuery,
        metric: Metric,
        b: &Buckets,
        lines: &mut Lines,
    ) -> anyhow::Result<()> {
        let mut filter = Where::default();
        filter.add("ts >= ?", b.from);
        filter.add("ts <= ?", b.to);
        if let Some(m) = &q.model {
            filter.add("model = ?", m.clone());
        }
        if let Some(run) = q.run {
            filter.add("run_id = ?", run);
        }
        if !matches!(metric, Metric::Calls) {
            filter.parts.push("tokens_known".into());
        }
        let sql = format!(
            "SELECT ts, model, status, out_tokens, gen_tps, prompt_tokens, prompt_s, ttft_ms FROM calls {}",
            filter.sql()
        );
        let mut cells: BTreeMap<String, Vec<Vec<(f64, f64)>>> = BTreeMap::new();
        let mut stmt = self.db.prepare_cached(&sql)?;
        let mut rows = stmt.query(params_from_iter(filter.values))?;
        while let Some(r) = rows.next()? {
            let status: CallStatus = from_word(r.get(2)?);
            let value = match metric {
                Metric::Tps => {
                    stats::usable_speed(status, r.get::<_, i64>(3)?.max(0) as u64, r.get(4)?)
                        .map(|v| (v, 1.0))
                }
                Metric::PromptTps => Some((r.get(5)?, r.get(6)?))
                    .filter(|(n, s)| status != CallStatus::Rejected && *n > 0.0 && *s > 0.0),
                Metric::Ttft(_) => r
                    .get::<_, Option<f64>>(7)?
                    .filter(|_| status != CallStatus::Rejected)
                    .map(|v| (v, 1.0)),
                _ => Some((1.0, 1.0)),
            };
            let Some(value) = value else { continue };
            let at = b.index(r.get(0)?);
            let model = r.get_ref(1)?.as_str()?;
            if !cells.contains_key(model) {
                cells.insert(model.into(), vec![Vec::new(); b.count]);
            }
            if let Some(line) = cells.get_mut(model) {
                line[at].push(value);
            }
        }
        for (model, buckets) in cells {
            let out = line(lines, Some(model), b);
            for (slot, values) in out.iter_mut().zip(buckets) {
                if values.is_empty() {
                    continue;
                }
                let first: Vec<f64> = values.iter().map(|v| v.0).collect();
                *slot = match metric {
                    Metric::Tps => stats::percentile(&first, 50.0),
                    Metric::Ttft(p) => stats::percentile(&first, p),
                    Metric::PromptTps => {
                        Some(first.iter().sum::<f64>() / values.iter().map(|v| v.1).sum::<f64>())
                    }
                    _ => Some(values.len() as f64),
                };
            }
        }
        Ok(())
    }

    fn model_name(&self, id: i64) -> anyhow::Result<String> {
        Ok(self
            .db
            .prepare_cached("SELECT name FROM models WHERE id = ?1")?
            .query_row(params![id], |r| r.get(0))?)
    }
}

fn line<'a>(lines: &'a mut Lines, model: Option<String>, b: &Buckets) -> &'a mut Vec<Option<f64>> {
    lines.entry(model).or_insert_with(|| vec![None; b.count])
}

fn finish(
    store: &Store,
    sums: BTreeMap<i64, Vec<(f64, f64)>>,
    join: Join,
    b: &Buckets,
    lines: &mut Lines,
) -> anyhow::Result<()> {
    for (id, cells) in sums {
        // 0 stands for the card, which has no model name.
        let model = if id == 0 {
            None
        } else {
            Some(store.model_name(id)?)
        };
        for (slot, (v, weight)) in line(lines, model, b).iter_mut().zip(cells) {
            if weight > 0.0 {
                *slot = Some(if join == Join::Mean { v / weight } else { v });
            }
        }
    }
    Ok(())
}
