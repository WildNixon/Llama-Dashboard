//! Small number helpers. "No numbers" is always `None`, never 0.
use dash_types::{Call, CallSource, CallStatus};

/// Fewest output tokens for a speed that is not mostly noise.
pub const STEADY_TOKENS: u64 = 20;

/// Nearest-rank percentile: always one of the given values. `p` is 0 to 100.
pub fn percentile(values: &[f64], p: f64) -> Option<f64> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    v.sort_by(f64::total_cmp);
    percentile_of_sorted(&v, p)
}

pub(crate) fn percentile_of_sorted(v: &[f64], p: f64) -> Option<f64> {
    let rank = (p / 100.0 * v.len() as f64).ceil() as usize;
    v.get(rank.clamp(1, v.len().max(1)) - 1).copied()
}

/// The usual median: the middle value, or the mean of the two in the middle.
pub fn median(values: &[f64]) -> Option<f64> {
    let mut v: Vec<f64> = values.iter().copied().filter(|x| x.is_finite()).collect();
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    Some(if v.len() % 2 == 1 {
        v[mid]
    } else {
        (v[mid - 1] + v[mid]) / 2.0
    })
}

/// The call's output speed, or `None` when it wrote too little to have one: llama.cpp reports 0 s for a single token.
pub fn output_speed(c: &Call) -> Option<f64> {
    usable_speed(c.status, c.out_tokens, c.gen_tps).filter(|_| c.tokens_known)
}

/// Whether a call belongs in sums and averages: it was not refused, and its token counts are known.
pub fn counts(c: &Call) -> bool {
    c.status != CallStatus::Rejected && c.tokens_known
}

pub(crate) fn usable_speed(status: CallStatus, out_tokens: u64, tps: Option<f64>) -> Option<f64> {
    let counts = status != CallStatus::Rejected && out_tokens >= 2;
    tps.filter(|t| counts && t.is_finite() && *t > 0.0)
}

/// Share of the prompt that did not have to be read again, 0 to 100. `None` when there was no prompt.
pub fn reuse_pct(new_tokens: u64, reused: u64) -> Option<f64> {
    let all = new_tokens + reused;
    (all > 0).then_some(reused as f64 / all as f64 * 100.0)
}

/// Rows worked out from counters cannot show reuse, so a 0 there means "not known".
pub fn knows_reuse(c: &Call) -> bool {
    c.source != CallSource::Counter && counts(c)
}

/// `12345` as `12,345`.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(d);
    }
    out
}

/// One decimal below 10, whole numbers above.
pub fn short(v: f64) -> String {
    if v.abs() < 9.95 {
        format!("{v:.1}")
    } else if v >= 0.0 {
        thousands(v.round() as u64)
    } else {
        format!("{v:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_are_nearest_rank() {
        let v = [15.0, 20.0, 35.0, 40.0, 50.0];
        assert_eq!(percentile(&v, 5.0), Some(15.0));
        assert_eq!(percentile(&v, 30.0), Some(20.0));
        assert_eq!(percentile(&v, 50.0), Some(35.0));
        assert_eq!(percentile(&v, 95.0), Some(50.0));
        assert_eq!(percentile(&[4.0, 1.0, 3.0, 2.0], 50.0), Some(2.0));
        assert_eq!(percentile(&[], 50.0), None);
        assert_eq!(percentile(&[f64::NAN], 50.0), None);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands(12), "12");
        assert_eq!(short(9.96), "10");
        assert_eq!(short(2.34), "2.3");
        assert_eq!(median(&[1.0, 2.0]), Some(1.5));
    }
}
