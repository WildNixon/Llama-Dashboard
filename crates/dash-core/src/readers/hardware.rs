//! The graphics card, and what each process holds on it.
use crate::{app::App, util};
use dash_platform::Platform;
use dash_types::Phase;
use std::collections::HashMap;

/// How long the last reading of the card is shown when new ones fail.
const KEEP_S: f64 = 10.0;

impl App {
    pub(crate) async fn hardware_pass(&self) {
        // Asking for the memory of each process takes long on Windows, and only the server's are ever shown.
        let off = matches!(self.live().phase, Phase::Stopped | Phase::Crashed);
        let look = move |s: &dyn Platform| {
            let memory = if off { HashMap::new() } else { s.gpu_memory() };
            (s.gpus(), memory)
        };
        let Some((gpus, memory)) = self.os(look).await else {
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
