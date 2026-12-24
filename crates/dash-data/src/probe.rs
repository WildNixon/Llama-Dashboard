//! Turns raw token probabilities into the probe's answer. Pure.
use dash_types::*;

/// One token: the chosen text, its probability, and the candidates with theirs.
pub type TokenProbs = (String, f64, Vec<(String, f64)>);

pub fn probe(model: &str, probs: &[TokenProbs], top: u32) -> Probe {
    let mut out = Probe {
        ok: true,
        model: model.into(),
        top,
        ..Default::default()
    };
    if probs.is_empty() {
        out.ok = false;
        out.error = Some(
            "The model returned no words with probabilities. Try a longer prompt, or ask for more tokens.".into(),
        );
        return out;
    }
    let mut entropies = Vec::new();
    for (text, p, candidates) in probs {
        let alternatives: Vec<Alternative> = candidates
            .iter()
            .take(if top == 0 { usize::MAX } else { top as usize })
            .map(|(text, p)| Alternative {
                text: text.clone(),
                p: probability(*p),
            })
            .collect();
        let entropy = entropy(&alternatives);
        entropies.extend(entropy);
        out.text += text;
        out.tokens.push(ProbeToken {
            text: text.clone(),
            p: probability(*p),
            entropy: entropy.unwrap_or(0.0),
            alternatives,
        });
    }
    if !entropies.is_empty() {
        out.mean_entropy = entropies.iter().sum::<f64>() / entropies.len() as f64;
    }
    out
}

fn probability(p: f64) -> f64 {
    if p.is_finite() {
        p.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Bits, over the candidates alone, as if nothing else were possible.
fn entropy(candidates: &[Alternative]) -> Option<f64> {
    let sum: f64 = candidates.iter().map(|c| c.p).sum();
    if sum <= 0.0 {
        return None;
    }
    let bits: f64 = candidates
        .iter()
        .map(|c| c.p / sum)
        .filter(|p| *p > 0.0)
        .map(|p| -p * p.log2())
        .sum();
    Some(bits.max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(text: &str, probs: &[f64]) -> (String, f64, Vec<(String, f64)>) {
        let c = probs
            .iter()
            .enumerate()
            .map(|(i, p)| (format!("{text}{i}"), *p));
        (text.into(), probs[0], c.collect())
    }

    #[test]
    fn entropy_is_in_bits_and_renormalised() {
        // Four equal candidates that add up to 0.4: 2 bits once renormalised. A sure one: 0 bits.
        let p = probe("m", &[token("a", &[0.1; 4]), token(" b", &[1.0, 0.0])], 10);
        assert!(p.ok && p.top == 10);
        assert!((p.tokens[0].entropy - 2.0).abs() < 1e-9);
        assert_eq!(p.tokens[1].entropy, 0.0);
        assert!((p.mean_entropy - 1.0).abs() < 1e-9);
        assert_eq!(p.text, "a b");
        assert_eq!(p.tokens[0].alternatives.len(), 4);
    }

    #[test]
    fn no_probabilities_is_an_error_not_certainty() {
        let p = probe("m", &[], 10);
        assert!(!p.ok && p.error.is_some());
        // A token without candidates does not pull the mean down.
        let p = probe(
            "m",
            &[token("a", &[0.5, 0.5]), ("b".into(), 0.9, vec![])],
            10,
        );
        assert!((p.mean_entropy - 1.0).abs() < 1e-9);
    }
}
