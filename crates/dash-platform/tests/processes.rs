//! The real platform with real processes. The program under test starts itself again as the child.
use dash_platform::{Look, Platform, Proc, ProcId, Spawn, native};
use std::collections::HashMap;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("dash-platform-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn all(platform: &dyn Platform) -> HashMap<u32, Proc> {
    platform.processes().expect("a list of processes")
}

/// The process listening on a port.
fn owner(platform: &dyn Platform, port: u16) -> ProcId {
    let pid = platform.listeners().unwrap()[&port];
    match platform.process(pid) {
        Look::There(p) => p.id(),
        other => panic!("{other:?}"),
    }
}

fn until(what: &str, mut check: impl FnMut() -> bool) {
    let start = Instant::now();
    while !check() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "never happened: {what}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Runs one of the helper "tests" below as a process of its own.
fn start(platform: &dyn Platform, dir: &Path, helper: &str) -> ProcId {
    let exe = std::env::current_exe().unwrap();
    let args: Vec<String> = [helper, "--exact", "--ignored", "--nocapture"]
        .map(String::from)
        .into();
    platform
        .spawn(&Spawn {
            exe: &exe,
            args: &args,
            cwd: dir,
            log: &dir.join("logs").join("server.log"),
        })
        .unwrap()
}

#[test]
#[ignore = "a helper that the other tests start as a process"]
fn helper_listens() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    std::fs::write("port", listener.local_addr().unwrap().port().to_string()).unwrap();
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
#[ignore = "a helper that the other tests start as a process"]
fn helper_has_a_child() {
    let dir = std::env::current_dir().unwrap();
    start(native().as_ref(), &dir, "helper_listens");
    std::thread::sleep(Duration::from_secs(60));
}

#[test]
#[ignore = "a helper that the other tests start as a process"]
fn helper_exits_with_7() {
    println!("out");
    eprintln!("err");
    std::process::exit(7);
}

fn port(dir: &Path) -> u16 {
    let mut port = None;
    until("the port is written", || {
        port = std::fs::read_to_string(dir.join("port"))
            .ok()
            .and_then(|t| t.parse().ok());
        port.is_some()
    });
    port.unwrap()
}

#[test]
fn output_is_appended_and_the_exit_code_kept() {
    let platform = native();
    let dir = folder("exit");
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    std::fs::write(dir.join("logs").join("server.log"), "before\n").unwrap();
    let pid = start(platform.as_ref(), &dir, "helper_exits_with_7").pid;
    until("it ends", || platform.exit_code(pid).is_some());
    assert_eq!(platform.exit_code(pid), Some(7));
    assert_eq!(
        platform.exit_code(pid),
        Some(7),
        "still known when asked again"
    );
    let log = std::fs::read_to_string(dir.join("logs").join("server.log")).unwrap();
    assert!(
        log.starts_with("before\n") && log.contains("out") && log.contains("err"),
        "{log}"
    );
    assert_eq!(platform.process(pid), Look::Gone);
    assert_eq!(
        platform.exit_code(std::process::id()),
        None,
        "not ours to tell"
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_tree_is_seen_and_ended() {
    let platform = native();
    let platform = platform.as_ref();
    let dir = folder("tree");
    let parent = start(platform, &dir, "helper_has_a_child");
    let port = port(&dir);
    let child = owner(platform, port);
    assert_ne!(child, parent);
    assert!(parent.may_have_started(&child));
    let processes = all(platform);
    assert_eq!(processes[&child.pid].parent, parent.pid);
    assert_eq!(processes[&parent.pid].parent, std::process::id());
    let exe = std::env::current_exe().unwrap();
    let name = exe.file_name().unwrap().to_string_lossy();
    assert_eq!(processes[&child.pid].name, name);
    assert_eq!(platform.exit_code(parent.pid), None);

    platform.kill(parent, true);
    // Windows can list a process for a moment after it has ended.
    until("both are gone", || {
        let gone = |id: &ProcId| platform.process(id.pid).is(id) == Some(false);
        gone(&parent) && gone(&child)
    });
    assert!(!platform.listeners().unwrap().contains_key(&port));
    until("the exit code is there", || {
        platform.exit_code(parent.pid).is_some()
    });
    assert_ne!(platform.exit_code(parent.pid), Some(0));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn killing_without_the_tree_leaves_the_child() {
    let platform = native();
    let platform = platform.as_ref();
    let dir = folder("one");
    let parent = start(platform, &dir, "helper_has_a_child");
    let port = port(&dir);
    let child = owner(platform, port);
    platform.kill(parent, false);
    assert!(all(platform).contains_key(&child.pid));
    platform.kill(child, true);
    until("the child is gone", || {
        !all(platform).contains_key(&child.pid)
    });
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_process_that_only_has_the_same_pid_is_left_alone() {
    let platform = native();
    let platform = platform.as_ref();
    let dir = folder("same");
    let it = start(platform, &dir, "helper_listens");
    port(&dir);
    let started = it.started.expect("a start time");
    for wrong in [Some(started - 1), Some(started + 1), None] {
        let other = ProcId {
            started: wrong,
            ..it
        };
        platform.kill(other, true);
        assert_eq!(platform.process(it.pid).is(&it), Some(true), "{wrong:?}");
    }
    platform.kill(it, true);
    until("it is gone", || platform.process(it.pid) == Look::Gone);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_program_that_is_not_there_is_a_clear_error() {
    let dir = folder("missing");
    let exe = dir.join("no-such-program");
    let log = dir.join("log");
    let error = native()
        .spawn(&Spawn {
            exe: &exe,
            args: &[],
            cwd: &dir,
            log: &log,
        })
        .unwrap_err();
    let text = format!("{error:#}");
    assert!(
        text.contains("no-such-program") && text.contains("settings"),
        "{text}"
    );
    let _ = std::fs::remove_dir_all(dir);
}

/// One test, as the environment belongs to the whole process.
#[cfg(unix)]
#[test]
fn the_card_and_the_awake_switch_are_files() {
    let dir = folder("files");
    let (card, awake) = (dir.join("card.json"), dir.join("awake"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let write = |used: u32| {
        let text = format!(
            r#"{{"gpus":[{{"name":"Card","used_mib":{used},"total_mib":24564}}],"memory":{{"{port}":[{used},12.5],"1":[9,9]}}}}"#
        );
        std::fs::write(&card, text).unwrap();
    };
    write(1000);
    // SAFETY: everything in this process reaches the environment through std, which locks it.
    unsafe {
        std::env::set_var("LLAMA_DASH_FAKE_GPU", &card);
        std::env::set_var("LLAMA_DASH_AWAKE_FILE", &awake);
    }
    let platform = native();
    assert_eq!(platform.gpus().unwrap()[0].used_mib, Some(1000.0));
    write(2000);
    assert_eq!(platform.gpus().unwrap()[0].used_mib, Some(2000.0));
    let memory = platform.gpu_memory();
    assert_eq!(memory.len(), 1);
    assert_eq!(memory[&std::process::id()], (2000.0, 12.5));
    std::fs::write(&card, "{ half").unwrap();
    assert_eq!(platform.gpus(), None);
    assert!(platform.gpu_memory().is_empty());
    platform.keep_awake(true);
    assert_eq!(std::fs::read_to_string(&awake).unwrap(), "on");
    platform.keep_awake(false);
    assert_eq!(std::fs::read_to_string(&awake).unwrap(), "off");
    assert!(platform.system_memory_mib().unwrap() > 100.0);
    let _ = std::fs::remove_dir_all(dir);
}
