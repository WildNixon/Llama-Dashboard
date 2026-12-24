//! Windows through its own API: no console window, no netstat, no taskkill.
use crate::{Look, Platform, Proc, ProcId, Spawn, gpu, is_llama_name, is_web_address, quote, tree};
use ::windows::{
    Win32::{
        Foundation::{
            CloseHandle, E_ACCESSDENIED, ERROR_INVALID_PARAMETER, ERROR_NO_MORE_FILES, FILETIME,
            HANDLE, HANDLE_FLAG_INHERIT, NO_ERROR, WAIT_OBJECT_0,
        },
        NetworkManagement::IpHelper::{
            GetExtendedTcpTable, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
        },
        Networking::WinSock::AF_INET,
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Performance::{
                PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_LARGE, PDH_HCOUNTER, PDH_HQUERY,
                PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
                PdhGetFormattedCounterArrayW, PdhOpenQueryW,
            },
            Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState},
            SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX},
            Threading::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
                CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT,
                GetExitCodeProcess, GetProcessTimes, InitializeProcThreadAttributeList,
                LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
                PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
                PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
                PROCESS_TERMINATE, QueryFullProcessImageNameW, STARTF_USESTDHANDLES,
                STARTUPINFOEXW, STARTUPINFOW, TerminateProcess, UpdateProcThreadAttribute,
                WaitForSingleObject,
            },
        },
        UI::{
            Shell::ShellExecuteW,
            WindowsAndMessaging::{MB_ICONERROR, MessageBoxW, SW_SHOWNORMAL},
        },
    },
    core::{HSTRING, PCWSTR, PWSTR, w},
};
use anyhow::{Context, Result, bail};
use dash_types::Gpu;
use std::{
    collections::HashMap,
    fs::File,
    mem::size_of,
    os::windows::io::AsRawHandle,
    sync::{Mutex, MutexGuard, mpsc},
};

const MIB: f64 = 1024.0 * 1024.0;

/// A handle closed when dropped.
struct Owned(HANDLE);

// SAFETY: a process or snapshot handle belongs to the whole process, not to one thread.
unsafe impl Send for Owned {}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: opened by this program and closed only here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

enum Ours {
    /// The open handle also keeps Windows from giving the pid to another process.
    Running(Owned),
    Ended(i64),
}

pub struct Windows {
    children: Mutex<HashMap<u32, Ours>>,
    gpu: gpu::Reader,
    counters: Mutex<Option<Counters>>,
    awake: mpsc::Sender<bool>,
}

impl Windows {
    pub fn new() -> Self {
        let (awake, wishes) = mpsc::channel();
        // The state belongs to the thread that sets it and ends with it, so it gets a thread that stays.
        std::thread::spawn(move || {
            for on in wishes {
                let flags = if on {
                    ES_CONTINUOUS | ES_SYSTEM_REQUIRED
                } else {
                    ES_CONTINUOUS
                };
                // SAFETY: a plain system call.
                unsafe { SetThreadExecutionState(flags) };
            }
        });
        Windows {
            children: Mutex::default(),
            gpu: gpu::Reader::default(),
            counters: Mutex::default(),
            awake,
        }
    }

    fn children(&self) -> MutexGuard<'_, HashMap<u32, Ours>> {
        self.children.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Platform for Windows {
    fn processes(&self) -> Option<HashMap<u32, Proc>> {
        let mut out = HashMap::new();
        // SAFETY: the entry has its size set and lives through the calls.
        unsafe {
            let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
                .map(Owned)
                .ok()?;
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut next = Process32FirstW(snapshot.0, &mut entry);
            while next.is_ok() {
                let end = entry.szExeFile.iter().position(|c| *c == 0);
                let name = &entry.szExeFile[..end.unwrap_or(entry.szExeFile.len())];
                let name = String::from_utf16_lossy(name);
                let pid = entry.th32ProcessID;
                // Asked for the few that matter: it takes a call or two for each.
                let started = is_llama_name(&name).then(|| id_of(pid).started).flatten();
                out.insert(
                    pid,
                    Proc {
                        pid,
                        parent: entry.th32ParentProcessID,
                        name,
                        started,
                    },
                );
                next = Process32NextW(snapshot.0, &mut entry);
            }
            // A list that broke off is as bad as none.
            let whole = next.is_err_and(|e| e.code() == ERROR_NO_MORE_FILES.to_hresult());
            (whole && !out.is_empty()).then_some(out)
        }
    }

    fn process(&self, pid: u32) -> Look {
        let process = match open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE) {
            Ok(p) => p,
            // Its way to say that there is no such process.
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Look::Gone,
            Err(_) => return Look::Unknown,
        };
        // SAFETY: the handle is open.
        if unsafe { WaitForSingleObject(process.0, 0) } == WAIT_OBJECT_0 {
            return Look::Gone;
        }
        match file_name(&process) {
            Some(name) => Look::There(Proc {
                pid,
                parent: 0,
                name,
                started: started(&process),
            }),
            None => Look::Unknown,
        }
    }

    fn listeners(&self) -> Option<HashMap<u16, u32>> {
        let table = tcp_table()?;
        // The port is in network order in the low two bytes.
        let port = |row: &MIB_TCPROW_OWNER_PID| (row.dwLocalPort as u16).swap_bytes();
        Some(table.iter().map(|r| (port(r), r.dwOwningPid)).collect())
    }

    fn is_llama(&self, name: &str) -> bool {
        is_llama_name(name)
    }

    fn spawn(&self, s: &Spawn) -> Result<ProcId> {
        let log = crate::open_log(s.log)?;
        let nothing = File::open("NUL").context("cannot open the NUL device")?;
        let exe = s.exe.to_string_lossy();
        let args = std::iter::once(&*exe).chain(s.args.iter().map(String::as_str));
        let line = quote::command_line(args);
        let flags = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
        // A job, for example of the terminal that started us, would end llama-server with us. Not every job lets go.
        let (pid, handle) =
            match create(s, &line, &nothing, &log, flags | CREATE_BREAKAWAY_FROM_JOB) {
                Err(e) if e.code() == E_ACCESSDENIED => create(s, &line, &nothing, &log, flags),
                other => other,
            }
            .with_context(|| crate::cannot_start(s))?;
        let started = started(&handle);
        self.children().insert(pid, Ours::Running(handle));
        Ok(ProcId { pid, started })
    }

    fn exit_code(&self, pid: u32) -> Option<i64> {
        let mut children = self.children();
        let ours = children.get_mut(&pid)?;
        if let Ours::Running(handle) = ours {
            let mut code = 0;
            // SAFETY: the handle is open as long as it is in the map.
            unsafe {
                if WaitForSingleObject(handle.0, 0) != WAIT_OBJECT_0 {
                    return None;
                }
                GetExitCodeProcess(handle.0, &mut code).ok()?;
            }
            *ours = Ours::Ended(i64::from(code));
        }
        match ours {
            Ours::Ended(code) => Some(*code),
            Ours::Running(_) => None,
        }
    }

    fn kill(&self, who: ProcId, whole_tree: bool) {
        if !id_of(who.pid).proved(&who) {
            return;
        }
        let ids = if whole_tree {
            let all = self.processes().unwrap_or_default();
            tree(who, &all, |p| id_of(p.pid))
        } else {
            vec![who]
        };
        let access = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
        let mut ended = Vec::new();
        for id in ids {
            let Ok(process) = open(id.pid, access) else {
                continue;
            };
            // Once more on the handle that ends it: with a handle open, the pid cannot change hands.
            let now = ProcId {
                pid: id.pid,
                started: started(&process),
            };
            // SAFETY: a plain call on a handle that lives through it.
            if now.proved(&id) && unsafe { TerminateProcess(process.0, 1) }.is_ok() {
                ended.push(process);
            }
        }
        for process in ended {
            // SAFETY: as above.
            unsafe { WaitForSingleObject(process.0, 3000) };
        }
    }

    fn gpus(&self) -> Option<Vec<Gpu>> {
        self.gpu.read()
    }

    fn gpu_memory(&self) -> HashMap<u32, (f64, f64)> {
        let mut counters = self.counters.lock().unwrap_or_else(|e| e.into_inner());
        if counters.is_none() {
            *counters = Counters::open().ok();
        }
        match counters.as_ref().map(Counters::read) {
            Some(Ok(memory)) => memory,
            // Opened again at the next call.
            _ => {
                *counters = None;
                HashMap::new()
            }
        }
    }

    fn keep_awake(&self, on: bool) {
        let _ = self.awake.send(on);
    }

    fn system_memory_mib(&self) -> Option<f64> {
        let mut status = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: the size is set and the value lives through the call.
        unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
        Some(status.ullTotalPhys as f64 / MIB)
    }

    fn open_browser(&self, url: &str) {
        if is_web_address(url) {
            let url = HSTRING::from(url);
            // SAFETY: the strings live through the call.
            unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
        }
    }

    fn open_app(&self, url: &str) {
        if !is_web_address(url) {
            return;
        }
        let args = HSTRING::from(format!("--app={url}"));
        // Windows knows where they are. Every Windows 10 and 11 has Edge.
        let opened = [w!("msedge.exe"), w!("chrome.exe")].iter().any(|browser| {
            // SAFETY: the strings live through the call.
            let done =
                unsafe { ShellExecuteW(None, w!("open"), *browser, &args, None, SW_SHOWNORMAL) };
            done.0 as usize > 32
        });
        if !opened {
            self.open_browser(url);
        }
    }

    fn show_error(&self, text: &str) {
        let text = HSTRING::from(text);
        // SAFETY: the strings live through the call.
        unsafe { MessageBoxW(None, &text, w!("Llama Dashboard"), MB_ICONERROR) };
    }
}

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> ::windows::core::Result<Owned> {
    // SAFETY: a plain system call.
    unsafe { OpenProcess(access, false, pid) }.map(Owned)
}

/// Who has this pid now.
fn id_of(pid: u32) -> ProcId {
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok();
    ProcId {
        pid,
        started: process.as_ref().and_then(started),
    }
}

/// The program's file name.
fn file_name(process: &Owned) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = text.len() as u32;
    // SAFETY: the buffer is `size` long and lives through the call.
    unsafe {
        QueryFullProcessImageNameW(
            process.0,
            PROCESS_NAME_WIN32,
            PWSTR(text.as_mut_ptr()),
            &mut size,
        )
    }
    .ok()?;
    let path = String::from_utf16_lossy(&text[..size as usize]);
    Some(path.rsplit('\\').next()?.to_string())
}

/// When a process started, in 100 ns steps.
fn started(process: &Owned) -> Option<u64> {
    let (mut created, mut other) = (FILETIME::default(), [FILETIME::default(); 3]);
    let [exit, kernel, user] = &mut other;
    // SAFETY: all four values live through the call.
    unsafe { GetProcessTimes(process.0, &mut created, exit, kernel, user) }.ok()?;
    Some(u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime))
}

/// The child gets the log and NUL, and no other handle of ours: an inherited pipe or socket would tie the two together.
fn create(
    s: &Spawn,
    line: &str,
    input: &File,
    log: &File,
    flags: PROCESS_CREATION_FLAGS,
) -> ::windows::core::Result<(u32, Owned)> {
    let (input, log) = (HANDLE(input.as_raw_handle()), HANDLE(log.as_raw_handle()));
    let handles = [input, log];
    let exe = HSTRING::from(s.exe);
    let cwd = HSTRING::from(s.cwd);
    // CreateProcessW may write into the command line.
    let mut line: Vec<u16> = line.encode_utf16().chain([0]).collect();
    // SAFETY: the attribute list, the handles it points to and all strings outlive the call that uses them.
    unsafe {
        for handle in handles {
            set_inheritable(handle)?;
        }
        let mut size = 0;
        // This first call only asks for the size and always reports an error.
        let _ = InitializeProcThreadAttributeList(None, 1, None, &mut size);
        let mut memory = vec![0u64; size.div_ceil(8)];
        let list = LPPROC_THREAD_ATTRIBUTE_LIST(memory.as_mut_ptr().cast());
        InitializeProcThreadAttributeList(Some(list), 1, None, &mut size)?;
        let added = UpdateProcThreadAttribute(
            list,
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
            Some(handles.as_ptr().cast()),
            size_of_val(&handles),
            None,
            None,
        );
        let startup = STARTUPINFOEXW {
            StartupInfo: STARTUPINFOW {
                cb: size_of::<STARTUPINFOEXW>() as u32,
                dwFlags: STARTF_USESTDHANDLES,
                hStdInput: input,
                hStdOutput: log,
                hStdError: log,
                ..Default::default()
            },
            lpAttributeList: list,
        };
        let mut made = PROCESS_INFORMATION::default();
        let created = added.and_then(|()| {
            CreateProcessW(
                PCWSTR(exe.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                true,
                flags | EXTENDED_STARTUPINFO_PRESENT,
                None,
                PCWSTR(cwd.as_ptr()),
                &startup.StartupInfo,
                &mut made,
            )
        });
        DeleteProcThreadAttributeList(list);
        created?;
        drop(Owned(made.hThread));
        Ok((made.dwProcessId, Owned(made.hProcess)))
    }
}

/// # Safety
/// The handle must be open.
unsafe fn set_inheritable(handle: HANDLE) -> ::windows::core::Result<()> {
    use ::windows::Win32::Foundation::SetHandleInformation;
    unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT) }
}

fn tcp_table() -> Option<Vec<MIB_TCPROW_OWNER_PID>> {
    let mut size = 0u32;
    // The table can grow between asking for its size and reading it.
    for _ in 0..5 {
        // u32 has the alignment the table needs.
        let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
        let target = (size > 0).then_some(buffer.as_mut_ptr().cast());
        // SAFETY: the buffer is `size` bytes or more.
        let result = unsafe {
            GetExtendedTcpTable(
                target,
                &mut size,
                false,
                u32::from(AF_INET.0),
                TCP_TABLE_OWNER_PID_LISTENER,
                0,
            )
        };
        if result == NO_ERROR.0 && !buffer.is_empty() {
            // A count, then the rows.
            let room = (buffer.len() - 1) * 4 / size_of::<MIB_TCPROW_OWNER_PID>();
            let count = (buffer[0] as usize).min(room);
            // SAFETY: `count` rows of plain numbers lie inside the buffer, aligned as u32.
            let rows = unsafe {
                std::slice::from_raw_parts(
                    buffer.as_ptr().add(1).cast::<MIB_TCPROW_OWNER_PID>(),
                    count,
                )
            };
            return Some(rows.to_vec());
        }
        size += 1024;
    }
    None
}

/// The counters behind the Task Manager's "Dedicated GPU memory" and "Shared GPU memory" columns.
struct Counters {
    query: PDH_HQUERY,
    dedicated: PDH_HCOUNTER,
    shared: PDH_HCOUNTER,
}

// SAFETY: used by one thread at a time, behind a mutex.
unsafe impl Send for Counters {}

impl Drop for Counters {
    fn drop(&mut self) {
        // SAFETY: opened in `open` and closed only here.
        unsafe { PdhCloseQuery(self.query) };
    }
}

impl Counters {
    fn open() -> Result<Self> {
        let mut counters = Counters {
            query: PDH_HQUERY::default(),
            dedicated: PDH_HCOUNTER::default(),
            shared: PDH_HCOUNTER::default(),
        };
        // SAFETY: the values live through the calls. The English names work on a Windows in any language.
        unsafe {
            check(PdhOpenQueryW(None, 0, &mut counters.query))?;
            let paths = [
                (
                    w!(r"\GPU Process Memory(*)\Dedicated Usage"),
                    &mut counters.dedicated,
                ),
                (
                    w!(r"\GPU Process Memory(*)\Shared Usage"),
                    &mut counters.shared,
                ),
            ];
            for (path, counter) in paths {
                check(PdhAddEnglishCounterW(counters.query, path, 0, counter))?;
            }
        }
        Ok(counters)
    }

    fn read(&self) -> Result<HashMap<u32, (f64, f64)>> {
        // SAFETY: the query is open.
        check(unsafe { PdhCollectQueryData(self.query) })?;
        let mut out: HashMap<u32, (f64, f64)> = HashMap::new();
        for (pid, mib) in values(self.dedicated)? {
            out.entry(pid).or_default().0 += mib;
        }
        for (pid, mib) in values(self.shared)? {
            out.entry(pid).or_default().1 += mib;
        }
        Ok(out)
    }
}

fn check(status: u32) -> Result<()> {
    if status != 0 {
        bail!("the Windows counters for GPU memory gave error {status:#x}");
    }
    Ok(())
}

/// (pid, MiB) for each instance. A process has one for each card.
fn values(counter: PDH_HCOUNTER) -> Result<Vec<(u32, f64)>> {
    let (mut bytes, mut count) = (0u32, 0u32);
    for _ in 0..5 {
        let item = size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>();
        let mut items =
            vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); (bytes as usize).div_ceil(item)];
        let target = (bytes > 0).then_some(items.as_mut_ptr());
        // SAFETY: the buffer is `bytes` or larger. The names point into it, so they are read before it goes.
        unsafe {
            match PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_LARGE,
                &mut bytes,
                &mut count,
                target,
            ) {
                0 => {
                    let used = items.iter().take(count as usize);
                    // 0 and 1 are "valid" and "new"; anything else has no value.
                    return Ok(used
                        .filter(|i| i.FmtValue.CStatus <= 1)
                        .filter_map(|i| {
                            let pid = pid_of(&i.szName.to_string().ok()?)?;
                            Some((pid, i.FmtValue.Anonymous.largeValue as f64 / MIB))
                        })
                        .collect());
                }
                PDH_MORE_DATA => {}
                other => check(other)?,
            }
        }
    }
    bail!("the Windows counters for GPU memory keep growing");
}

/// From `pid_1234_luid_0x00000000_0x0000D3B5_phys_0`.
fn pid_of(instance: &str) -> Option<u32> {
    instance
        .strip_prefix("pid_")?
        .split('_')
        .next()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pid_is_in_the_instance_name() {
        assert_eq!(pid_of("pid_1234_luid_0x0_0xD3B5_phys_0"), Some(1234));
        assert_eq!(pid_of("_total"), None);
    }

    #[test]
    fn the_system_calls_answer() {
        let platform = Windows::new();
        let me = std::process::id();
        let Look::There(alone) = platform.process(me) else {
            panic!("we are here");
        };
        assert!(alone.started.is_some());
        assert_eq!(platform.process(0), Look::Gone);
        let me = &platform.processes().unwrap()[&me];
        assert_eq!(me.name, alone.name);
        assert!(me.name.to_lowercase().ends_with(".exe"));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let listeners = platform.listeners().unwrap();
        assert_eq!(listeners.get(&port), Some(&std::process::id()));
        assert!(platform.system_memory_mib().unwrap() > 500.0);
        platform.gpu_memory();
        platform.gpus();
        platform.keep_awake(true);
        platform.keep_awake(false);
    }
}
