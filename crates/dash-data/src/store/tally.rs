//! The sums of a run. Each call is added once, so a long run costs no more to show than a short one.
use crate::stats;
use dash_types::*;
use std::collections::BTreeMap;

/// Rows in the "slowest calls" table.
const SLOWEST: usize = 5;

/// Sorted when it is asked, which takes next to no time when all but the last few are in order already.
#[derive(Default)]
struct Numbers(Vec<f64>);

impl Numbers {
    fn add(&mut self, n: Option<f64>) {
        self.0.extend(n.filter(|n| n.is_finite()));
    }

    fn take_out(&mut self, n: Option<f64>) {
        if let Some(at) = self.0.iter().position(|v| Some(*v) == n) {
            self.0.remove(at);
        }
    }

    fn percentile(&mut self, p: f64) -> Option<f64> {
        self.0.sort_by(f64::total_cmp);
        stats::percentile_of_sorted(&self.0, p)
    }
}

/// Refused calls and those with unknown counts are only counted.
#[derive(Default)]
struct Sums {
    counted: ModelSummary,
    speeds: Numbers,
    first_tokens: Numbers,
}

impl Sums {
    fn add(&mut self, c: &Call) {
        let s = &mut self.counted;
        s.calls += 1;
        s.not_ok += u64::from(c.status != CallStatus::Ok);
        if stats::counts(c) {
            s.prompt_tokens += c.prompt_tokens;
            s.reused_tokens += c.reused_tokens;
            s.out_tokens += c.out_tokens;
            s.draft_tokens += c.draft_tokens.unwrap_or(0);
            s.draft_accepted += c.draft_accepted.unwrap_or(0);
            self.first_tokens.add(c.ttft_ms);
        }
        self.speeds.add(stats::output_speed(c));
    }

    fn summary(&mut self, model: &str) -> ModelSummary {
        ModelSummary {
            model: model.into(),
            tps_p50: self.speeds.percentile(50.0),
            ttft_p50_ms: self.first_tokens.percentile(50.0),
            ttft_p95_ms: self.first_tokens.percentile(95.0),
            ..self.counted.clone()
        }
    }
}

#[derive(Default)]
pub(super) struct Tally {
    /// Id of the newest call that was added.
    pub last: i64,
    all: Sums,
    models: BTreeMap<String, Sums>,
    counts: RunSummary,
}

impl Tally {
    pub fn add(&mut self, c: &Call) {
        self.last = self.last.max(c.id);
        self.all.add(c);
        match self.models.get_mut(&c.model) {
            Some(m) => m.add(c),
            None => self.models.entry(c.model.clone()).or_default().add(c),
        }
        let n = &mut self.counts;
        *match c.status {
            CallStatus::Ok => &mut n.ok,
            CallStatus::Rejected => &mut n.rejected,
            CallStatus::Error => &mut n.errors,
            CallStatus::Cancelled => &mut n.cancelled,
            CallStatus::Truncated => &mut n.truncated,
        } += 1;
        n.unknown_tokens += u64::from(!c.tokens_known);
        if stats::counts(c) && c.total_s > 0.0 {
            let after = |a: &Call| {
                let by_time = a.ts.total_cmp(&c.ts).then(a.id.cmp(&c.id));
                c.total_s.total_cmp(&a.total_s).then(by_time).is_gt()
            };
            let at = n.slowest.iter().position(after);
            n.slowest.insert(at.unwrap_or(n.slowest.len()), c.clone());
            n.slowest.truncate(SLOWEST);
        }
    }

    /// The gateway learnt more about a call that was added before: whose it was, and when its first token came.
    pub fn enriched(&mut self, before: &Call, now: &Call) {
        if stats::counts(now) {
            for s in [Some(&mut self.all), self.models.get_mut(&now.model)] {
                let Some(s) = s else { continue };
                s.first_tokens.take_out(before.ttft_ms);
                s.first_tokens.add(now.ttft_ms);
            }
        }
        for c in self.counts.slowest.iter_mut().filter(|c| c.id == now.id) {
            *c = now.clone();
        }
    }

    /// One summary for each model, by name.
    pub fn by_model(&mut self) -> Vec<ModelSummary> {
        let models = self.models.iter_mut();
        models.map(|(name, sums)| sums.summary(name)).collect()
    }

    pub fn summary(&mut self) -> RunSummary {
        let all = self.all.summary("");
        RunSummary {
            calls: all.calls,
            prompt_tokens: all.prompt_tokens,
            reused_tokens: all.reused_tokens,
            out_tokens: all.out_tokens,
            tps_p50: all.tps_p50,
            ttft_p50_ms: all.ttft_p50_ms,
            ttft_p95_ms: all.ttft_p95_ms,
            by_model: self.by_model(),
            ..self.counts.clone()
        }
    }
}
