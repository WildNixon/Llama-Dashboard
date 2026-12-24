//! Everything that asks the operating system. Windows for real use, Linux for tests, `Fake` for unit tests. All calls block.
mod fake;
mod gpu;
#[cfg(unix)]
mod linux;
#[cfg(any(windows, test))]
mod quote;
#[cfg(windows)]
mod windows;

use anyhow::Context;
use dash_types::Gpu;
use std::{collections::HashMap, path::Path, sync::Arc};

pub use fake::{Fake, FakeState};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
}

pub struct Spawn<'a> {
    pub exe: &'a Path,
    pub args: &'a [String],
    pub cwd: &'a Path,
    pub log: &'a Path,
}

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

pub fn native() -> Arc<dyn Platform> {
    #[cfg(windows)]
    return Arc::new(windows::Windows::new());
    #[cfg(unix)]
    return Arc::new(linux::Linux::default());
}

/// llama-server, or the stand-in that tests and demo mode run.
fn is_llama_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix(".exe").unwrap_or(&name);
    matches!(name, "llama-server" | "fake-llama-server")
}

/// `root` and everything below it, parents first.
fn tree(root: u32, processes: &HashMap<u32, Proc>) -> Vec<u32> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        let children = processes.values().filter(|p| p.parent == parent);
        let new: Vec<u32> = children
            .map(|p| p.pid)
            .filter(|pid| *pid != 0 && !out.contains(pid))
            .collect();
        out.extend(new);
        i += 1;
    }
    out
}

/// The dashboard only ever opens its own page.
fn is_web_address(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn open_log(path: &Path) -> anyhow::Result<std::fs::File> {
    if let Some(folder) = path.parent() {
        // If this fails, opening the file says why.
        let _ = std::fs::create_dir_all(folder);
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| {
            let path = path.display();
            format!("cannot write the log file {path}. Check that the folder exists and is not read-only")
        })
}

fn cannot_start(s: &Spawn) -> String {
    let exe = s.exe.display();
    format!("cannot start {exe}. Check the path to llama-server in the settings")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tree_is_followed_down_and_loops_end() {
        let procs: HashMap<u32, Proc> = [(2, 1), (3, 2), (4, 3), (5, 1), (0, 0)]
            .into_iter()
            .map(|(pid, parent)| {
                let name = String::new();
                (pid, Proc { pid, parent, name })
            })
            .collect();
        assert_eq!(tree(2, &procs), [2, 3, 4]);
        assert_eq!(tree(9, &procs), [9]);
    }

    #[test]
    fn only_llama_server_is_llama_server() {
        for yes in [
            "llama-server",
            "llama-server.exe",
            "Llama-Server.EXE",
            "fake-llama-server",
        ] {
            assert!(is_llama_name(yes), "{yes}");
        }
        for no in [
            "llama-server2",
            "my-llama-server",
            "python",
            "",
            "llama-server.exe.bak",
        ] {
            assert!(!is_llama_name(no), "{no}");
        }
    }
}
