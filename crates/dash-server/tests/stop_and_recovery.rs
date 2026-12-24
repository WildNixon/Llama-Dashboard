//! Stop at every bad moment, and what happens after a crash.
mod common;
use common::*;
use dash_core::{App, Options, config::Config};
use dash_platform::{Look, Platform, Proc, ProcId, Spawn};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

const LIMIT: Duration = Duration::from_secs(5);

/// Presses Stop, and checks that it is quick and thorough.
async fn stop(d: &Dash) {
    let begun = Instant::now();
    d.act("/api/server/stop", json!({"confirm": true})).await;
    let took = begun.elapsed();
    assert!(took < LIMIT, "stop took {took:?}");
    let s = d.state().await;
    assert_eq!(
        (&s["server"]["phase"], &s["server"]["step"]),
        (&json!("stopped"), &json!(""))
    );
    assert!(!port_open(d.router));
}

/// Starts an action, waits until it is well under way, presses Stop, and returns the action's own answer.
async fn stopped(d: &Dash, path: &str, body: Value, under_way: impl AsyncFnMut() -> bool) -> Value {
    let press = async {
        d.until("the action is under way", 15, under_way).await;
        stop(d).await;
        Instant::now()
    };
    let ((_, answer), pressed) = tokio::join!(d.post(path, body), press);
    assert!(
        pressed.elapsed() < Duration::from_secs(1),
        "the cancelled request hung on"
    );
    assert!(
        answer["ok"] == false
            && answer["error"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("stop"),
        "{answer}"
    );
    answer
}

#[tokio::test]
async fn stop_during_a_slow_start() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"slow_start_ms": 60000}));
    stopped(&d, "/api/server/start", json!({}), async || {
        d.state().await["server"]["phase"] == "starting"
    })
    .await;
    d.fake(json!({}));
    d.act("/api/server/start", json!({})).await;
}

#[tokio::test]
async fn stop_during_a_stuck_setup() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"hang_load": [B]}));
    let loading = async || d.model(B).await["status"] == "loading";
    stopped(&d, "/api/profile/apply", json!({"name": "small"}), loading).await;
    let s = d.state().await;
    assert!(s["lease"]["holder"].is_null() && s["profile"]["active"].is_null());
    d.fake(json!({}));
    d.act("/api/profile/apply", json!({"name": "small"})).await;
}

#[tokio::test]
async fn stop_during_a_stuck_reload_and_with_actions_waiting() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.fake(json!({"hang_load": [A]}));
    let waiting = async {
        d.until("the reload hangs", 15, async || {
            d.model(A).await["status"] == "loading"
        })
        .await;
        d.post("/api/models/load", json!({"model": B})).await.1
    };
    let reload = stopped(
        &d,
        "/api/models/settings",
        json!({"model": A, "ctx": 2048}),
        async || {
            // Late enough for the other request to be in the queue.
            let loading = d.model(A).await["status"] == "loading";
            tokio::time::sleep(Duration::from_millis(300)).await;
            loading
        },
    );
    let (w, _) = tokio::join!(waiting, reload);
    assert_eq!(w["ok"], false, "a waiting action went on after Stop");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(d.state().await["server"]["phase"], "stopped");
}

#[tokio::test]
async fn stop_during_a_test_generation_and_a_speed_test() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    // So slow that the test generation is still running.
    d.fake(json!({"gen_tps": 1}));
    let testing = async || d.model(A).await["stats"]["busy"] == 1;
    stopped(&d, "/api/profile/apply", json!({"name": "one/p"}), testing).await;
    d.act(
        "/api/bench/start",
        json!({"project": "one", "profile": "p", "model": A}),
    )
    .await;
    d.until("the speed test generates", 15, testing).await;
    stop(&d).await;
    d.until("the speed test is over", 3, async || {
        d.ok("/api/bench").await["bench"]["status"] == "cancelled"
    })
    .await;
    assert_eq!(d.state().await["server"]["phase"], "stopped");
}

#[tokio::test]
async fn stop_ends_a_projects_run_and_nothing_restarts() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true\nauto_restart = true", "");
    let id = d.leased("one", json!({})).await;
    stop(&d).await;
    assert_eq!(d.lease(&id).await["status"], "failed");
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(
        d.state().await["server"]["phase"],
        "stopped",
        "Stop was undone by a restart"
    );
}

#[tokio::test]
async fn a_crash_overnight_is_repaired() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true\nauto_restart = true", "");
    let id = d.leased("one", json!({})).await;
    let pid = d.pid().await;
    kill(pid);
    let s = d
        .state_where("running again", 20, |s| {
            s["server"]["phase"] == "running"
                && s["server"]["pid"] != pid
                && s["lease"]["holder"]["message"]
                    .to_string()
                    .contains("Restarted")
        })
        .await;
    assert_eq!(
        (&s["lease"]["holder"]["id"], &s["lease"]["holder"]["status"]),
        (&json!(id), &json!("active"))
    );
    assert_eq!(find(&s["models"], "id", A)["status"], "loaded");
    let run = d.ok(&format!("/api/runs/{}", s["run"]["id"])).await["run"].clone();
    let kinds: Vec<&str> = run["summary"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .collect();
    assert!(
        kinds.contains(&"crash") && kinds.contains(&"restart"),
        "{kinds:?}"
    );
}

#[tokio::test]
async fn an_old_style_setup_recovers_only_when_its_project_says_so() {
    let d = Dash::new(json!({})).await;
    d.project("one", "auto_restart = true", "");
    d.act("/api/profile/apply", json!({"name": "one/p"})).await;
    let pid = d.pid().await;
    kill(pid);
    d.state_where("running again", 20, |s| {
        s["server"]["phase"] == "running" && s["server"]["pid"] != pid
    })
    .await;
    d.state_where("set up again", 20, |s| {
        s["lease"]["holder"]["message"]
            .to_string()
            .contains("Restarted")
    })
    .await;
    d.act(
        "/api/profile/apply",
        json!({"name": "small", "confirm": true}),
    )
    .await;
    let pid = d.pid().await;
    kill(pid);
    d.state_where("crashed", 10, |s| {
        s["server"]["phase"] == "crashed" && s["lease"]["holder"].is_null()
    })
    .await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(d.state().await["server"]["phase"], "crashed");
}

const SETTINGS: &str = "FAKE_LLAMA_CONFIG";

/// The dashboard runs inside this test, so the waits between restarts can be short. The fake server then takes its
/// settings from this process's environment, so the test starts itself again with that set.
#[test]
fn three_failed_restarts_and_then_no_more() {
    if std::env::var_os(SETTINGS).is_some() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        return runtime.block_on(three_failed_restarts());
    }
    let dir = tempfile::tempdir().unwrap();
    let again = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "three_failed_restarts_and_then_no_more",
            "--nocapture",
        ])
        .env(SETTINGS, dir.path().join("fake.json"))
        .status();
    assert!(again.unwrap().success());
}

async fn three_failed_restarts() {
    let set =
        |c: Value| std::fs::write(std::env::var_os(SETTINGS).unwrap(), c.to_string()).unwrap();
    set(json!({"load_ms": 50, "gen_tps": 400}));
    let d = Dash::folder(json!({}));
    d.project("one", "allow_unattended = true\nauto_restart = true", "");
    let (cfg, _) = Config::load(&d.path("config.json"));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", d.port))
        .await
        .unwrap();
    let options = Options {
        restart_waits_s: vec![0.1, 0.2, 0.3],
        ..Options::new(d.dir.path())
    };
    let app = App::boot(options, cfg, vec![], dash_platform::native())
        .await
        .unwrap();
    tokio::spawn(dash_server::serve(app, listener));

    let id = d.leased("one", json!({})).await;
    set(json!({"fail_load": [A]}));
    kill(d.pid().await);
    let l = d.lease_is(&id, "failed").await;
    assert!(l["message"].as_str().unwrap().contains("3 restarts"), "{l}");
    d.state_where("the server is left off", 10, |s| {
        s["server"]["phase"] == "stopped"
    })
    .await;
    let run = d.ok(&format!("/api/runs/{}", l["run_id"])).await["run"].clone();
    let n = run["summary"]["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["kind"] == "restart")
        .count();
    assert_eq!((n, &run["status"]), (3, &json!("failed")));
}

/// The system as it is, only that it gives no lists while `blind`, as Windows can when it is out of memory.
struct SometimesBlind {
    system: Arc<dyn Platform>,
    blind: AtomicBool,
}

impl SometimesBlind {
    fn sees(&self) -> Option<()> {
        (!self.blind.load(Ordering::Relaxed)).then_some(())
    }
}

impl Platform for SometimesBlind {
    fn processes(&self) -> Option<HashMap<u32, Proc>> {
        self.sees().and_then(|()| self.system.processes())
    }
    fn listeners(&self) -> Option<HashMap<u16, u32>> {
        self.sees().and_then(|()| self.system.listeners())
    }
    fn process(&self, pid: u32) -> Look {
        self.system.process(pid)
    }
    fn is_llama(&self, name: &str) -> bool {
        self.system.is_llama(name)
    }
    fn spawn(&self, s: &Spawn) -> anyhow::Result<ProcId> {
        self.system.spawn(s)
    }
    fn exit_code(&self, pid: u32) -> Option<i64> {
        self.system.exit_code(pid)
    }
    fn kill(&self, who: ProcId, tree: bool) {
        self.system.kill(who, tree);
    }
    fn gpus(&self) -> Option<Vec<dash_types::Gpu>> {
        None
    }
    fn gpu_memory(&self) -> HashMap<u32, (f64, f64)> {
        HashMap::new()
    }
    fn keep_awake(&self, _: bool) {}
    fn system_memory_mib(&self) -> Option<f64> {
        None
    }
    fn open_browser(&self, _: &str) {}
}

#[tokio::test]
async fn a_failed_look_at_the_processes_is_not_a_crash() {
    let d = Dash::folder(json!({}));
    d.project("one", "allow_unattended = true", "");
    let (cfg, _) = Config::load(&d.path("config.json"));
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", d.port))
        .await
        .unwrap();
    let system = Arc::new(SometimesBlind {
        system: dash_platform::native(),
        blind: AtomicBool::new(false),
    });
    let app = App::boot(Options::new(d.dir.path()), cfg, vec![], system.clone())
        .await
        .unwrap();
    tokio::spawn(dash_server::serve(app, listener));
    let id = d.leased("one", json!({"ttl_s": 60})).await;
    let pid = d.pid().await;

    system.blind.store(true, Ordering::Relaxed);
    let begun = Instant::now();
    while begun.elapsed() < Duration::from_secs(4) {
        let s = d.state().await;
        assert_eq!(s["server"]["phase"], "running", "{s}");
        assert_eq!(s["server"]["pid"], pid);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(d.lease(&id).await["status"], "active");
    // A real end is still seen, by a look at the process itself.
    kill(pid);
    d.lease_is(&id, "failed").await;
}

/// A server can be silent for long, for example while it reads a large prompt.
#[cfg(unix)]
#[tokio::test]
async fn a_silent_server_stays_ours_when_the_dashboard_starts_again() {
    let mut d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true", "");
    let id = d.leased("one", json!({"ttl_s": 120})).await;
    let pid = d.pid().await;
    let signal = |name: &str| {
        let done = std::process::Command::new("kill")
            .args([name, &pid.to_string()])
            .status();
        assert!(done.unwrap().success());
    };
    signal("-STOP");
    d.relaunch().await;
    let s = d.state().await;
    signal("-CONT");
    assert_eq!(
        (&s["server"]["phase"], &s["server"]["pid"]),
        (&json!("running"), &json!(pid))
    );
    let s = d
        .state_where("it answers again", 10, |s| {
            s["server"]["responsive"] == true
        })
        .await;
    assert_eq!(s["server"]["pid"], pid);
    assert_eq!(d.lease(&id).await["status"], "active");
    stop(&d).await;
    assert!(!alive(pid));
}
