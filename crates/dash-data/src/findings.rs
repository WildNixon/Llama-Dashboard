//! Rules from docs/API.md, "Findings". Pure. No data, no finding.
use dash_types::*;

#[derive(Debug, Clone, Default)]
pub struct Facts<'a> {
    pub state: Option<&'a State>,
    /// Calls of the last 15 minutes.
    pub calls: &'a [Call],
    /// (model, its own median tokens per second)
    pub medians: &'a [(String, f64)],
    pub system_memory_mib: Option<f64>,
    /// `cache-ram` in force for each loaded model, in MiB. -1 is no limit.
    pub cache_ram_mib: &'a [(String, i64)],
}
pub fn findings(f: &Facts) -> Vec<Finding> { let _ = f; todo!() }
/// Card bandwidth divided by the model's size on the card. None without both, and for models that read only part of themselves for each token (mixture of experts, Gemma's E2B and E4B).
pub fn speed_limit(bandwidth_gbs: Option<f64>, model_path: &str, size: Option<u64>, last_tps: f64) -> Option<SpeedLimit> { let _ = (bandwidth_gbs, model_path, size, last_tps); todo!() }
/// One sentence on where fixed text should go, from a model's reuse figures.
pub fn reuse_advice(m: &ModelSummary) -> String { let _ = m; todo!() }
