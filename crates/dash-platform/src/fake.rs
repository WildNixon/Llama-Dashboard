//! A platform made of plain values, for unit tests of the code that uses one.
use crate::{Look, Platform, Proc, ProcId, Spawn, is_llama_name, tree};
use anyhow::{Result, bail};
use dash_types::Gpu;
use std::{
    collections::HashMap,
    sync::{Mutex, MutexGuard},
};

#[derive(Debug, Clone, Default)]
pub struct FakeState {
    pub processes: HashMap<u32, Proc>,
    pub listeners: HashMap<u16, u32>,
    /// The next lists of processes and of listeners fail, this many times.
    pub no_lists: u32,
    pub exit_codes: HashMap<u32, i64>,
    pub gpus: Option<Vec<Gpu>>,
    pub gpu_memory: HashMap<u32, (f64, f64)>,
    pub system_memory_mib: Option<f64>,
    /// When set, `spawn` fails with this text.
    pub spawn_error: Option<String>,
    /// Program and arguments of each `spawn`, in order.
    pub spawned: Vec<Vec<String>>,
    pub killed: Vec<u32>,
    pub awake: bool,
    pub opened: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Fake {
    state: Mutex<FakeState>,
}

impl Fake {
    pub fn state(&self) -> MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Platform for Fake {
    fn processes(&self) -> Option<HashMap<u32, Proc>> {
        let mut state = self.state();
        if state.no_lists > 0 {
            state.no_lists -= 1;
            return None;
        }
        Some(state.processes.clone())
    }

    fn process(&self, pid: u32) -> Look {
        let found = self.state().processes.get(&pid).cloned();
        found.map_or(Look::Gone, Look::There)
    }

    fn listeners(&self) -> Option<HashMap<u16, u32>> {
        let mut state = self.state();
        if state.no_lists > 0 {
            state.no_lists -= 1;
            return None;
        }
        Some(state.listeners.clone())
    }

    fn is_llama(&self, name: &str) -> bool {
        is_llama_name(name)
    }

    fn spawn(&self, s: &Spawn) -> Result<ProcId> {
        let mut state = self.state();
        if let Some(text) = &state.spawn_error {
            bail!("{text}");
        }
        let mut command = vec![s.exe.display().to_string()];
        command.extend(s.args.iter().cloned());
        state.spawned.push(command);
        let pid = 1000 + state.spawned.len() as u32;
        let name = s
            .exe
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent = std::process::id();
        let new = Proc {
            pid,
            parent,
            name,
            started: Some(u64::from(pid)),
        };
        let id = new.id();
        state.processes.insert(pid, new);
        Ok(id)
    }

    fn exit_code(&self, pid: u32) -> Option<i64> {
        self.state().exit_codes.get(&pid).copied()
    }

    fn kill(&self, who: ProcId, whole_tree: bool) {
        let mut state = self.state();
        let now = state.processes.get(&who.pid).map(Proc::id);
        if !now.is_some_and(|n| n.proved(&who)) {
            return;
        }
        let ids = if whole_tree {
            tree(who, &state.processes, Proc::id)
        } else {
            vec![who]
        };
        for ProcId { pid, .. } in ids {
            state.killed.push(pid);
            state.processes.remove(&pid);
            state.exit_codes.insert(pid, 1);
            state.listeners.retain(|_, owner| *owner != pid);
        }
    }

    fn gpus(&self) -> Option<Vec<Gpu>> {
        self.state().gpus.clone()
    }

    fn gpu_memory(&self) -> HashMap<u32, (f64, f64)> {
        self.state().gpu_memory.clone()
    }

    fn keep_awake(&self, on: bool) {
        self.state().awake = on;
    }

    fn system_memory_mib(&self) -> Option<f64> {
        self.state().system_memory_mib
    }

    fn open_browser(&self, url: &str) {
        self.state().opened.push(url.to_string());
    }
}
