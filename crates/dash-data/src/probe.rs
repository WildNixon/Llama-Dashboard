//! Turns raw token probabilities into the probe's answer. Pure.
use dash_types::*;
pub fn probe(model: &str, probs: &[(String, f64, Vec<(String, f64)>)], top: u32) -> Probe { let _ = (model, probs, top); todo!() }
