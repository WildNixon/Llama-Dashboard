//! Memory estimates from `llama-fit-params -fitp on`, which reads the file's header and loads nothing onto the card.
use dash_types::{Fit, FitModel, ProfileModel};
use std::path::Path;

/// `llama-fit-params` beside a llama-server.
pub fn beside(server_exe: &Path) -> std::path::PathBuf {
    let _ = server_exe;
    todo!()
}
/// Runs it for one model, with a time limit of 60 s. Failures come back in `FitModel::error`.
pub async fn estimate(
    exe: &Path,
    model_path: &Path,
    id: &str,
    m: &ProfileModel,
    gpu_layers: i64,
) -> FitModel {
    let _ = (exe, model_path, id, m, gpu_layers);
    todo!()
}
pub fn parse(output: &str) -> anyhow::Result<(f64, f64, f64)> {
    let _ = output;
    todo!()
}
/// Totals, verdict and one plain sentence, by the rules in docs/API.md.
pub fn judge(
    models: Vec<FitModel>,
    card_mib: Option<f64>,
    other_used_mib: Option<f64>,
    margin_mib: f64,
) -> Fit {
    let _ = (models, card_mib, other_used_mib, margin_mib);
    todo!()
}
