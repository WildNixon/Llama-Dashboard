//! Running `llama-fit-params` for a page that asks at every change: one at a time, and never twice for the same thing.
use crate::app::lock;
use dash_engine::fit;
use dash_types::{FitModel, ProfileModel};
use std::{collections::HashMap, path::Path, sync::Mutex, time::SystemTime};

const KEPT: usize = 256;

/// Size and time of a file, to see that it is still the same one.
type Mark = Option<(u64, Option<SystemTime>)>;
type Key = (String, Mark, Vec<String>, Mark);

/// What a model needs does not depend on what else is on the card, so an answer stays good for as long as the files.
/// The verdict does, and is worked out anew each time.
#[derive(Default)]
pub struct Estimates {
    one_at_a_time: tokio::sync::Mutex<()>,
    known: Mutex<HashMap<Key, FitModel>>,
    /// The newest request for each thing the page asks about.
    newest: Mutex<HashMap<String, u64>>,
}

fn mark(path: &Path) -> Mark {
    let f = std::fs::metadata(path).ok()?;
    Some((f.len(), f.modified().ok()))
}

impl Estimates {
    /// Takes a number for a request. A later one for the same thing makes it out of date.
    pub fn ask(&self, what: &str) -> u64 {
        let mut newest = lock(&self.newest);
        let n = newest.entry(what.into()).or_default();
        *n += 1;
        *n
    }

    pub fn is_newest(&self, what: &str, number: u64) -> bool {
        lock(&self.newest).get(what) == Some(&number)
    }

    /// None when `wanted` said no by the time it was this one's turn.
    pub async fn row(
        &self,
        exe: &Path,
        model: &Path,
        m: &ProfileModel,
        gpu_layers: i64,
        wanted: impl Fn() -> bool,
    ) -> Option<FitModel> {
        let key = (
            exe.to_string_lossy().into_owned(),
            mark(exe),
            fit::arguments(model, m, gpu_layers),
            mark(model),
        );
        let found = || {
            let row = lock(&self.known).get(&key).cloned()?;
            Some(FitModel {
                id: m.id.clone(),
                ..row
            })
        };
        if let Some(row) = found() {
            return Some(row);
        }
        let _turn = self.one_at_a_time.lock().await;
        if !wanted() {
            return None;
        }
        // The one before may have asked the same.
        if let Some(row) = found() {
            return Some(row);
        }
        let row = fit::estimate(exe, model, &m.id, m, gpu_layers).await;
        if row.error.is_none() {
            let mut known = lock(&self.known);
            if known.len() >= KEPT {
                known.clear();
            }
            known.insert(key, row.clone());
        }
        Some(row)
    }
}
