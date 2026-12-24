//! Linux, for tests. The card and the "stay awake" switch are files, so that a test can set and read them.
use crate::{Look, Platform, Proc, ProcId, Spawn, gpu, is_llama_name, is_web_address, tree};
use anyhow::{Context, Result};
use dash_types::Gpu;
use serde_json::Value;
use std::{
    collections::HashMap,
    fs,
    io::Error,
    os::unix::process::{CommandExt, ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

/// `{"gpus":[Gpu],"memory":{"<port>":[dedicated,shared]}}`
const FAKE_GPU: &str = "LLAMA_DASH_FAKE_GPU";
const AWAKE_FILE: &str = "LLAMA_DASH_AWAKE_FILE";
const SIGKILL: i32 = 9;

unsafe extern "C" {
    fn setsid() -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
}

enum Ours {
    Running(Child),
    Ended(i64),
}

type Owners = HashMap<u64, Option<(u32, PathBuf)>>;

/// A socket without an owner may be on its way to another process, so it is looked up again after this time.
const OWNERS_AGAIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Linux {
    children: Mutex<HashMap<u32, Ours>>,
    gpu: gpu::Reader,
    /// Who holds each listening socket: the pid, and the entry in /proc that proves it. None for a socket of a process
    /// that we may not look at.
    owners: Mutex<(Option<Instant>, Owners)>,
}

impl Linux {
    fn children(&self) -> MutexGuard<'_, HashMap<u32, Ours>> {
        self.children.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Platform for Linux {
    fn processes(&self) -> Option<HashMap<u32, Proc>> {
        let all = fs::read_dir("/proc")
            .ok()?
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
            .filter_map(|pid| Some((pid, process(pid)?)))
            .collect();
        Some(all)
    }

    fn process(&self, pid: u32) -> Look {
        process(pid).map_or(Look::Gone, Look::There)
    }

    fn listeners(&self) -> Option<HashMap<u16, u32>> {
        let sockets = listening_sockets(&fs::read_to_string("/proc/net/tcp").ok()?);
        let mut kept = self.owners.lock().unwrap_or_else(|e| e.into_inner());
        let (looked, owners) = &mut *kept;
        let fresh = looked.is_some_and(|t| t.elapsed() < OWNERS_AGAIN);
        let still = |inode, owner: &Option<(u32, PathBuf)>| match owner {
            Some((_, link)) => socket(link) == Some(inode),
            None => fresh,
        };
        // Going through all files of all processes is slow, so only when a socket is new or has changed hands.
        let known = |inode: &u64| owners.get(inode).is_some_and(|o| still(*inode, o));
        if !sockets.keys().all(known) {
            *owners = find_owners(&sockets)?;
            *looked = Some(Instant::now());
        }
        let mut out = HashMap::new();
        for (inode, port) in &sockets {
            if let Some(Some((pid, _))) = owners.get(inode) {
                let first = out.entry(*port).or_insert(*pid);
                *first = (*first).min(*pid);
            }
        }
        Some(out)
    }

    fn is_llama(&self, name: &str) -> bool {
        is_llama_name(name)
    }

    fn spawn(&self, s: &Spawn) -> Result<ProcId> {
        let log = crate::open_log(s.log)?;
        let mut command = Command::new(s.exe);
        command
            .args(s.args)
            .current_dir(s.cwd)
            .stdin(Stdio::null())
            .stdout(
                log.try_clone()
                    .context("the log file cannot be shared with the program")?,
            )
            .stderr(log);
        // SAFETY: setsid is async-signal-safe and touches no memory of this process.
        unsafe {
            command.pre_exec(|| match setsid() {
                -1 => Err(Error::last_os_error()),
                _ => Ok(()),
            });
        }
        let child = command.spawn().with_context(|| crate::cannot_start(s))?;
        let pid = child.id();
        // Also there when the process has ended already: nobody has collected it yet.
        let started = stat(pid).and_then(|s| s.started);
        self.children().insert(pid, Ours::Running(child));
        Ok(ProcId { pid, started })
    }

    fn exit_code(&self, pid: u32) -> Option<i64> {
        let mut children = self.children();
        let ours = children.get_mut(&pid)?;
        if let Ours::Running(child) = ours {
            let status = child.try_wait().ok()??;
            *ours = Ours::Ended(code(status));
        }
        match ours {
            Ours::Ended(code) => Some(*code),
            Ours::Running(_) => None,
        }
    }

    fn kill(&self, who: ProcId, whole_tree: bool) {
        let there = |id: &ProcId| process(id.pid).is_some_and(|p| p.id().proved(id));
        if !there(&who) {
            return;
        }
        let ids = if whole_tree {
            tree(who, &self.processes().unwrap_or_default(), Proc::id)
        } else {
            vec![who]
        };
        for id in &ids {
            // 0 and negative numbers would mean whole groups.
            if let Ok(pid @ 2..) = i32::try_from(id.pid) {
                // SAFETY: a plain system call.
                unsafe { kill(pid, SIGKILL) };
            }
        }
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) && ids.iter().any(there) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn gpus(&self) -> Option<Vec<Gpu>> {
        match std::env::var_os(FAKE_GPU) {
            Some(_) => serde_json::from_value(fake_card()?["gpus"].clone())
                .ok()
                .filter(|g: &Vec<Gpu>| !g.is_empty()),
            None => self.gpu.read(),
        }
    }

    fn gpu_memory(&self) -> HashMap<u32, (f64, f64)> {
        let card = fake_card().unwrap_or(Value::Null);
        let Some(memory) = card["memory"].as_object().filter(|m| !m.is_empty()) else {
            return HashMap::new();
        };
        let owners = self.listeners().unwrap_or_default();
        let mut out: HashMap<u32, (f64, f64)> = HashMap::new();
        for (port, used) in memory {
            let owner = port.parse().ok().and_then(|p: u16| owners.get(&p));
            let (Some(pid), Some(dedicated)) = (owner, used[0].as_f64()) else {
                continue;
            };
            let sum = out.entry(*pid).or_default();
            sum.0 += dedicated;
            sum.1 += used[1].as_f64().unwrap_or(0.0);
        }
        out
    }

    fn keep_awake(&self, on: bool) {
        if let Some(path) = std::env::var_os(AWAKE_FILE) {
            let _ = fs::write(path, if on { "on" } else { "off" });
        }
    }

    fn system_memory_mib(&self) -> Option<f64> {
        let text = fs::read_to_string("/proc/meminfo").ok()?;
        let line = text.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
        let kib: f64 = line.split_whitespace().next()?.parse().ok()?;
        Some(kib / 1024.0)
    }

    fn open_browser(&self, url: &str) {
        if !is_web_address(url) {
            return;
        }
        let mut command = Command::new("xdg-open");
        command
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if let Ok(mut child) = command.spawn() {
            std::thread::spawn(move || child.wait());
        }
    }
}

/// None for a process that is gone or has ended.
fn process(pid: u32) -> Option<Proc> {
    let stat = stat(pid).filter(|s| !s.ended)?;
    // The short name is cut to 15 characters, so the program's own file name is better.
    let name = fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .and_then(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
        .map_or(stat.name, |n| n.trim_end_matches(" (deleted)").to_string());
    Some(Proc {
        pid,
        parent: stat.parent,
        name,
        started: stat.started,
    })
}

#[derive(Debug, PartialEq)]
struct Stat {
    parent: u32,
    name: String,
    /// Ended, but not collected by its parent yet.
    ended: bool,
    /// Clock ticks since the PC was started.
    started: Option<u64>,
}

fn stat(pid: u32) -> Option<Stat> {
    parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// From `pid (name) state parent ...`, with the start as field 22. The name can hold spaces and brackets.
fn parse_stat(stat: &str) -> Option<Stat> {
    let (start, rest) = stat.rsplit_once(')')?;
    let (_, name) = start.split_once('(')?;
    let mut fields = rest.split_whitespace();
    let ended = matches!(fields.next()?, "Z" | "X");
    Some(Stat {
        parent: fields.next()?.parse().ok()?,
        name: name.to_string(),
        ended,
        started: fields.nth(17).and_then(|t| t.parse().ok()),
    })
}

/// Socket inode to port, for listening sockets in /proc/net/tcp.
fn listening_sockets(table: &str) -> HashMap<u64, u16> {
    const LISTEN: &str = "0A";
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            // The fields 1, 3 and 9.
            let local = fields.nth(1)?;
            let _listens = fields.nth(1).filter(|state| *state == LISTEN)?;
            let inode = fields.nth(5)?.parse().ok()?;
            let port = u16::from_str_radix(local.rsplit_once(':')?.1, 16).ok()?;
            Some((inode, port))
        })
        .collect()
}

fn socket(link: &Path) -> Option<u64> {
    let to = fs::read_link(link).ok()?;
    to.to_str()?
        .strip_prefix("socket:[")?
        .strip_suffix(']')?
        .parse()
        .ok()
}

fn find_owners(sockets: &HashMap<u64, u16>) -> Option<Owners> {
    let mut out: Owners = sockets.keys().map(|inode| (*inode, None)).collect();
    let dir = fs::read_dir("/proc").ok()?;
    let mut pids: Vec<u32> = dir
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect();
    // A child that inherited the socket comes after its parent.
    pids.sort_unstable();
    for pid in pids {
        let Ok(files) = fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for link in files.flatten().map(|f| f.path()) {
            if let Some(owner) = socket(&link).and_then(|i| out.get_mut(&i)) {
                owner.get_or_insert((pid, link));
            }
        }
    }
    Some(out)
}

fn fake_card() -> Option<Value> {
    let bytes = fs::read(std::env::var_os(FAKE_GPU)?).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// A signal as the shell shows it: 128 + its number.
fn code(status: ExitStatus) -> i64 {
    let signal = || 128 + status.signal().unwrap_or(0);
    i64::from(status.code().unwrap_or_else(signal))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_socket_without_an_owner_is_looked_up_again() {
        let ours = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = ours.local_addr().unwrap().port();
        let sockets = listening_sockets(&fs::read_to_string("/proc/net/tcp").unwrap());
        let nobody: Owners = sockets.keys().map(|inode| (*inode, None)).collect();
        let owner_after = |t: Duration| {
            let l = Linux::default();
            *l.owners.lock().unwrap() = (Instant::now().checked_sub(t), nobody.clone());
            l.listeners().unwrap().get(&port).copied()
        };
        assert_eq!(owner_after(OWNERS_AGAIN), Some(std::process::id()));
        // Other tests open sockets too, and a new one makes all be looked up.
        let mut looks = (0..20).map(|_| owner_after(Duration::ZERO));
        assert!(looks.any(|o| o.is_none()));
    }

    #[test]
    fn stat_with_an_awkward_name() {
        let line = "7 (a) b (c)) S 3 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 222 23";
        let want = Stat {
            parent: 3,
            name: "a) b (c)".into(),
            ended: false,
            started: Some(222),
        };
        assert_eq!(parse_stat(line), Some(want));
        assert!(parse_stat("7 (gone) Z 3 1").unwrap().ended);
        assert_eq!(parse_stat("garbage"), None);
    }
}
