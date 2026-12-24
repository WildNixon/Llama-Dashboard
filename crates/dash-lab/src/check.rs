//! The comparison with llama.cpp that decides whether anything is drawn.

use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// Largest accepted difference in natural-log probability.
pub const TOLERANCE: f64 = 0.05;
/// How many of llama.cpp's top predictions must agree.
pub const COMPARED: usize = 5;

/// llama.cpp's answer for one prompt. Only `top` is required.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Reference {
    /// Token and log-probability, most likely first.
    pub top: Vec<(u32, f64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<Vec<u32>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Context size per slot of the server that answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub n_ctx: Option<usize>,
    /// The llama.cpp build that answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
}

impl Reference {
    pub fn read(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| {
            format!(
                "Cannot read the reference {}. Make one with: dash-lab reference --server URL --model ID --tokens ...",
                path.display()
            )
        })?;
        serde_json::from_str(&text).with_context(|| {
            format!(
                "{} is not a reference file. It must look like {{\"top\": [[token, logprob], ...]}}. Make one with: dash-lab reference",
                path.display()
            )
        })
    }

    /// Refuses a reference that could not prove anything.
    pub fn validate(&self, tokens: &[u32], vocab: usize) -> Result<()> {
        if self.top.is_empty() {
            bail!(
                "The reference holds no predictions, so nothing can be checked. Make a new one with: dash-lab reference"
            );
        }
        if let Some(theirs) = &self.tokens
            && theirs != tokens
        {
            bail!(
                "The reference was made for other tokens than the ones given. Make a new one for this prompt."
            );
        }
        for (i, (token, logprob)) in self.top.iter().enumerate() {
            if *token as usize >= vocab {
                bail!(
                    "The reference names token {token}, but this model has only {vocab} tokens. It was made with another model."
                );
            }
            if !logprob.is_finite() || *logprob > 0.0 {
                bail!(
                    "The reference gives token {token} the log-probability {logprob}. It must be a number of 0 or less."
                );
            }
            if self.top[..i].iter().any(|(other, _)| other == token) {
                bail!(
                    "The reference names token {token} twice. Make a new one with: dash-lab reference"
                );
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Comparison {
    pub rows: Vec<Row>,
    pub max_difference: f64,
    pub tolerance: f64,
    /// Why the check failed; empty when it passed.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub token: u32,
    pub llama_cpp: f64,
    pub dash_lab: f64,
    pub difference: f64,
}

impl Comparison {
    pub fn passed(&self) -> bool {
        self.problems.is_empty()
    }
}

/// Compares the raw scores for the next token with the reference.
pub fn compare(logits: &[f32], reference: &Reference) -> Comparison {
    let ours = log_softmax(logits);
    let mut theirs = reference.top.clone();
    theirs.sort_by(|a, b| b.1.total_cmp(&a.1));
    theirs.truncate(COMPARED);

    let mut problems = Vec::new();
    let rows: Vec<Row> = theirs
        .iter()
        .map(|(token, llama_cpp)| {
            let dash_lab = ours.get(*token as usize).copied().unwrap_or(f64::NAN);
            Row {
                token: *token,
                llama_cpp: *llama_cpp,
                dash_lab,
                difference: (dash_lab - llama_cpp).abs(),
            }
        })
        .collect();
    let mut max_difference = 0f64;
    for row in &rows {
        if row.difference.is_nan() || row.difference > TOLERANCE {
            problems.push(format!(
                "token {}: llama.cpp says {:.4}, dash-lab {:.4}, a difference of {:.4}",
                row.token, row.llama_cpp, row.dash_lab, row.difference
            ));
        }
        max_difference = max_difference.max(row.difference);
    }

    // Each value can be within tolerance while two tokens still trade places by
    // more than it.
    for (i, first) in rows.iter().enumerate() {
        for second in &rows[i + 1..] {
            let turned = second.dash_lab - first.dash_lab;
            if turned > 0.0 && turned + (first.llama_cpp - second.llama_cpp) > TOLERANCE {
                problems.push(format!(
                    "tokens {} and {} are in the other order",
                    first.token, second.token
                ));
            }
        }
    }

    // A likely token of ours that llama.cpp's list leaves out.
    if let Some(last) = rows.last().map(|r| r.llama_cpp) {
        for (token, logprob) in top(&ours, rows.len()) {
            if rows.iter().all(|r| r.token != token) && logprob > last + TOLERANCE {
                problems.push(format!(
                    "token {token} has {logprob:.4} in dash-lab but is not in llama.cpp's top {}",
                    rows.len()
                ));
            }
        }
    }
    Comparison {
        rows,
        max_difference,
        tolerance: TOLERANCE,
        problems,
    }
}

pub fn log_softmax(logits: &[f32]) -> Vec<f64> {
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max) as f64;
    let sum: f64 = logits.iter().map(|l| (*l as f64 - max).exp()).sum();
    let total = max + sum.ln();
    logits.iter().map(|l| *l as f64 - total).collect()
}

/// The `count` largest values with their positions, largest first.
pub fn top(values: &[f64], count: usize) -> Vec<(u32, f64)> {
    let mut best: Vec<(u32, f64)> = Vec::with_capacity(count + 1);
    for (i, value) in values.iter().enumerate() {
        if best.len() == count && best.last().is_some_and(|b| *value <= b.1) {
            continue;
        }
        let at = best.partition_point(|b| b.1 >= *value);
        best.insert(at, (i as u32, *value));
        best.truncate(count);
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGITS: [f32; 8] = [3.0, 1.0, 2.5, 0.0, 2.0, 1.5, -1.0, -4.0];

    fn right() -> Reference {
        Reference {
            top: top(&log_softmax(&LOGITS), 6),
            ..Default::default()
        }
    }

    #[test]
    fn equal_predictions_pass() {
        let result = compare(&LOGITS, &right());
        assert!(result.passed(), "{:?}", result.problems);
        assert_eq!(result.rows.len(), COMPARED);
        assert!(result.max_difference < 1e-9);
    }

    #[test]
    fn a_shift_past_the_tolerance_fails_and_one_inside_it_passes() {
        for (shift, passes) in [(0.04, true), (0.06, false), (-0.06, false)] {
            let mut reference = right();
            reference.top[3].1 += shift;
            assert_eq!(compare(&LOGITS, &reference).passed(), passes, "{shift}");
        }
    }

    #[test]
    fn a_missing_top_token_fails() {
        let mut reference = right();
        reference.top.remove(0);
        let result = compare(&LOGITS, &reference);
        assert!(result.problems[0].contains("not in llama.cpp's top"));
    }

    #[test]
    fn close_tokens_that_trade_places_fail() {
        let logits = [2.04f32, 2.0, 1.0, 0.5, 0.2, 0.0];
        let ours = log_softmax(&logits);
        let mut reference = Reference {
            top: top(&ours, 5),
            ..Default::default()
        };
        assert!(compare(&logits, &reference).passed());
        reference.top[0].0 = 1;
        reference.top[1].0 = 0;
        let result = compare(&logits, &reference);
        assert!(result.max_difference < TOLERANCE);
        assert!(result.problems[0].contains("other order"), "{result:?}");
    }

    #[test]
    fn scores_that_are_not_numbers_fail() {
        let logits = [f32::NAN; 8];
        assert!(!compare(&logits, &right()).passed());
    }

    #[test]
    fn useless_references_are_refused() {
        let tokens = [1, 2];
        let with = |top: Vec<(u32, f64)>| Reference {
            top,
            ..Default::default()
        };
        for (reference, word) in [
            (with(vec![]), "no predictions"),
            (with(vec![(9, -1.0)]), "only 8 tokens"),
            (with(vec![(1, 0.5)]), "0 or less"),
            (with(vec![(1, -0.5), (1, -0.6)]), "twice"),
            (
                Reference {
                    tokens: Some(vec![1, 3]),
                    ..right()
                },
                "other tokens",
            ),
        ] {
            let error = reference.validate(&tokens, 8).unwrap_err().to_string();
            assert!(error.contains(word), "{error}");
        }
        right().validate(&tokens, 8).unwrap();
    }
}
