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
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, path::Path, sync::Arc};

pub use fake::{Fake, FakeState};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub parent: u32,
    pub name: String,
    /// When it started, in steps of the system's own. None when that is not known; Windows tells it here for
    /// llama-server only.
    pub started: Option<u64>,
}

/// One certain process. A pid alone is given to another process after the first has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcId {
    pub pid: u32,
    pub started: Option<u64>,
}

impl Proc {
    pub fn id(&self) -> ProcId {
        ProcId {
            pid: self.pid,
            started: self.started,
        }
    }
}

impl ProcId {
    /// Certainly the same process: both start times are known and equal.
    pub fn proved(&self, other: &ProcId) -> bool {
        self.started.is_some() && self == other
    }

    /// Whether `child`, which names our pid as its parent's, can be our child: it did not start before us.
    pub fn may_have_started(&self, child: &ProcId) -> bool {
        matches!((self.started, child.started), (Some(us), Some(it)) if it >= us)
    }
}

/// What a look at one process found.
#[derive(Debug, Clone, PartialEq)]
pub enum Look {
    There(Proc),
    Gone,
    /// The system did not say. This is not `Gone`.
    Unknown,
}

impl Look {
    /// Whether this very process still runs. None when that cannot be told now.
    pub fn is(&self, id: &ProcId) -> Option<bool> {
        match self {
            Self::There(p) => Some(match (p.started, id.started) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            }),
            Self::Gone => Some(false),
            Self::Unknown => None,
        }
    }
}

pub struct Spawn<'a> {
    pub exe: &'a Path,
    pub args: &'a [String],
    pub cwd: &'a Path,
    pub log: &'a Path,
}

pub trait Platform: Send + Sync + 'static {
    /// None when the system did not give the list, which says nothing about the processes.
    fn processes(&self) -> Option<HashMap<u32, Proc>>;
    /// One process, asked for by itself. Its `parent` is 0 where that would cost another list.
    fn process(&self, pid: u32) -> Look;
    /// Listening TCP port on IPv4, to the process that owns it. None as for `processes`.
    fn listeners(&self) -> Option<HashMap<u16, u32>>;
    /// Whether the name is llama-server's here.
    fn is_llama(&self, name: &str) -> bool;
    /// Starts a program that OUTLIVES this one, with no window, stdout and stderr appended to `log`.
    fn spawn(&self, s: &Spawn) -> anyhow::Result<ProcId>;
    /// Exit code when a process started by `spawn` has ended. None while it runs, or when it is not ours.
    fn exit_code(&self, pid: u32) -> Option<i64>;
    /// Ends a process, and its children when `tree`. Does nothing when the pid now belongs to another process or when
    /// the start time is not known, and leaves out children that are older than their parent. Only ever called for
    /// llama-server.
    fn kill(&self, who: ProcId, tree: bool);
    /// None when no card can be read. At most 1 s old.
    fn gpus(&self) -> Option<Vec<Gpu>>;
    /// Card memory by process: (dedicated MiB, shared MiB). Shared is what did not fit on the card. Empty when unknown.
    fn gpu_memory(&self) -> HashMap<u32, (f64, f64)>;
    /// Keeps the PC awake (the screen may sleep) until called with false. Released if this program dies.
    fn keep_awake(&self, on: bool);
    fn system_memory_mib(&self) -> Option<f64>;
    fn open_browser(&self, url: &str);
    /// A window of its own, without the bars of the browser, where the system can do that.
    fn open_app(&self, url: &str) {
        self.open_browser(url);
    }
    /// For someone who does not see the console.
    fn show_error(&self, _text: &str) {}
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

/// `root` and everything it started, parents first. `id` tells who has a pid now. A pid is used again after its process
/// has ended, but the children of the first go on naming it; they are older than the process that has it now.
pub fn tree(
    root: ProcId,
    processes: &HashMap<u32, Proc>,
    id: impl Fn(&Proc) -> ProcId,
) -> Vec<ProcId> {
    let mut out = vec![root];
    let mut i = 0;
    while i < out.len() {
        let parent = out[i];
        let children = processes.values().filter(|p| p.parent == parent.pid);
        let new: Vec<ProcId> = children
            .filter(|p| p.pid != 0 && !out.iter().any(|o| o.pid == p.pid))
            .map(&id)
            .filter(|c| parent.may_have_started(c))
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
        // 6 was started by an earlier process 2, 7 by nobody knows whom.
        let all = [
            (2, 1, Some(10)),
            (3, 2, Some(10)),
            (4, 3, Some(12)),
            (5, 1, Some(9)),
            (0, 0, None),
            (6, 2, Some(9)),
            (7, 2, None),
            (8, 6, Some(20)),
        ];
        let procs: HashMap<u32, Proc> = all
            .into_iter()
            .map(|(pid, parent, started)| {
                let name = String::new();
                (
                    pid,
                    Proc {
                        pid,
                        parent,
                        name,
                        started,
                    },
                )
            })
            .collect();
        let below = |pid, started| -> Vec<u32> {
            let ids = tree(ProcId { pid, started }, &procs, Proc::id);
            ids.iter().map(|p| p.pid).collect()
        };
        assert_eq!(below(2, Some(10)), [2, 3, 4]);
        assert_eq!(below(9, Some(1)), [9]);
        assert_eq!(below(2, None), [2], "no proof, no children");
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
