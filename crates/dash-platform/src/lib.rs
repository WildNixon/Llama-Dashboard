//! Everything that asks the operating system. Windows for real use, Linux for tests, `Fake` for unit tests. All calls block.
use dash_types::Gpu;
use std::{collections::HashMap, path::Path, sync::Arc};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc { pub pid: u32, pub parent: u32, pub name: String }

pub struct Spawn<'a> { pub exe: &'a Path, pub args: &'a [String], pub cwd: &'a Path, pub log: &'a Path }

pub trait Platform: Send + Sync + 'static {
    fn processes(&self) -> HashMap<u32, Proc>;
    /// Listening TCP port on IPv4, to the process that owns it.
    fn listeners(&self) -> HashMap<u16, u32>;
    /// Whether the name is llama-server's here.
    fn is_llama(&self, name: &str) -> bool;
    /// Starts a program that OUTLIVES this one, with no window, stdout and stderr appended to `log`. Returns the pid.
    fn spawn(&self, s: &Spawn) -> anyhow::Result<u32>;
    /// Exit code when a process started by `spawn` has ended. None while it runs, or when it is not ours.
    fn exit_code(&self, pid: u32) -> Option<i64>;
    /// Ends a process, and its children when `tree`. Only ever called for llama-server.
    fn kill(&self, pid: u32, tree: bool);
    /// None when no card can be read. At most 1 s old.
    fn gpus(&self) -> Option<Vec<Gpu>>;
    /// Card memory by process: (dedicated MiB, shared MiB). Shared is what did not fit on the card. Empty when unknown.
    fn gpu_memory(&self) -> HashMap<u32, (f64, f64)>;
    /// Keeps the PC awake (the screen may sleep) until called with false. Released if this program dies.
    fn keep_awake(&self, on: bool);
    fn system_memory_mib(&self) -> Option<f64>;
    fn open_browser(&self, url: &str);
}

pub fn native() -> Arc<dyn Platform> { todo!() }
