//! What to test and what the numbers mean. Pure; dash-core does the measuring.
use dash_types::*;
/// The default tests for a model as the profile has it. Skips any that would change nothing.
pub fn default_tests(m: &ProfileModel) -> Vec<BenchChange> { let _ = m; todo!() }
/// The model with one change applied. Setting names: `ctx`, `slots`, `cache-type`, or any llama-server flag.
pub fn apply(m: &ProfileModel, c: &BenchChange) -> anyhow::Result<ProfileModel> { let _ = (m, c); todo!() }
/// Median, lowest and highest. The caller has already dropped the warm-up.
pub fn summarise(change: Option<BenchChange>, tps: &[f64], ttft_ms: &[f64]) -> BenchResult { let _ = (change, tps, ttft_ms); todo!() }
/// Advice and recommendation, by the rule in docs/API.md. The first result is the baseline.
pub fn decide(results: &[BenchResult]) -> (String, Option<BenchChange>) { let _ = results; todo!() }
/// Fixed prompts: one short, one that quotes a long text back.
pub fn prompts() -> Vec<String> { todo!() }
