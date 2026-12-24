//! The graphics card, and what each process holds on it.
use crate::{app::App, util};

/// How long the last reading of the card is shown when new ones fail.
const KEEP_S: f64 = 10.0;

impl App {
    pub(crate) async fn hardware_pass(&self) {
        let Some((gpus, memory)) = self.os(|s| (s.gpus(), s.gpu_memory())).await else {
            return;
        };
        let now = util::now();
        let mut l = self.live();
        if gpus.is_some() {
            l.gpus = gpus;
            l.gpus_at = now;
        } else if now - l.gpus_at > KEEP_S {
            l.gpus = None;
        }
        l.memory = memory;
    }
}
