//! Ordinary calls.
use dash_types::*;

/// 2026-12-24 00:00:00 UTC, on a whole minute.
pub const T0: f64 = 1_798_070_400.0;

/// A good call of 100 tokens at `tps`.
pub fn call(model: &str, ts: f64, tps: f64) -> Call {
    let gen_s = 100.0 / tps;
    Call {
        time: "2026-12-24T01:00:00".into(),
        ts,
        model: model.into(),
        project: Some("novel".into()),
        engine: "default".into(),
        prompt_tokens: 1000,
        prompt_s: 1.0,
        reused_tokens: 500,
        out_tokens: 100,
        gen_s,
        total_s: gen_s + 1.0,
        gen_tps: Some(tps),
        ttft_ms: Some(1000.0),
        n_ctx: Some(16384),
        ..Default::default()
    }
}
