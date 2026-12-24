//! One self-contained HTML page for a run: no scripts, no outside files, everything escaped, readable when printed.
use dash_types::*;
/// `speed` is the run's `tps` history, drawn as an inline SVG.
pub fn html(run: &Run, speed: &History) -> String { let _ = (run, speed); todo!() }
