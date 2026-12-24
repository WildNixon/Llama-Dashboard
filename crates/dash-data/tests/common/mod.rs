//! Shared by the tests: a folder that goes away again, and ordinary calls.
#![allow(dead_code)]
use dash_data::store::Store;
use dash_types::*;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

pub struct Folder(PathBuf);
impl Folder {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("dash-data-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    pub fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    pub fn store(&self) -> Store {
        Store::open(&self.file("dash.db")).unwrap()
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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
