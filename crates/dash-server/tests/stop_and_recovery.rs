//! Stop at every bad moment, and what happens after a crash.
use dash_platform::{Look, Platform, Proc, ProcId, Spawn};
use dash_test::*;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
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

#[test]
fn three_failed_restarts_and_then_no_more() {
    in_own_process(
        "three_failed_restarts_and_then_no_more",
        three_failed_restarts(),
    );
}

async fn three_failed_restarts() {
    fake_here(json!({"load_ms": 50, "gen_tps": 400}));
    let d = Dash::folder(json!({}));
    d.project("one", "allow_unattended = true\nauto_restart = true", "");
    d.inside(
        |o| o.restart_waits_s = vec![0.1, 0.2, 0.3],
        dash_platform::native(),
    )
    .await;

    let id = d.leased("one", json!({})).await;
    fake_here(json!({"fail_load": [A]}));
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
    /// What it started.
    started: Mutex<Vec<ProcId>>,
    /// How long it takes to say that a program was started.
    slow_ms: u64,
}

impl SometimesBlind {
    fn new(slow_ms: u64) -> Arc<Self> {
        Arc::new(Self {
            system: dash_platform::native(),
            blind: AtomicBool::new(false),
            started: Mutex::default(),
            slow_ms,
        })
    }

    fn alive(&self) -> Vec<ProcId> {
        let started = self.started.lock().unwrap();
        let runs = |id: &&ProcId| self.system.process(id.pid).is(id) != Some(false);
        started.iter().filter(runs).copied().collect()
    }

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
        let id = self.system.spawn(s)?;
        self.started.lock().unwrap().push(id);
        std::thread::sleep(Duration::from_millis(self.slow_ms));
        Ok(id)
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
    let system = SometimesBlind::new(0);
    d.inside(|_| {}, system.clone()).await;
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

/// A start is cut short while the system still starts the program, by Stop and by whoever gives up the lease. The program
/// must not live on unknown: it would hold the port and the card.
#[tokio::test]
async fn a_start_that_is_cut_short_leaves_no_server() {
    for slow_ms in [0, 300] {
        let d = Dash::folder(json!({}));
        d.project("one", "allow_unattended = true", "");
        let system = SometimesBlind::new(slow_ms);
        d.inside(|_| {}, system.clone()).await;
        for wait in [0, 5, 10, 15, 20, 30, 40, 60, 90, 130, 200] {
            let what = format!("spawn {slow_ms} ms, stopped after {wait} ms");
            let start = async {
                if wait % 20 == 0 {
                    d.post("/api/server/start", json!({})).await
                } else {
                    d.post("/api/profile/apply", json!({"name": "small2"}))
                        .await
                }
            };
            let press = async {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                stop(&d).await;
                assert_eq!(system.alive(), [], "{what}");
            };
            tokio::join!(start, press);
            // Nor does one come up later.
            tokio::time::sleep(Duration::from_millis(slow_ms + 50)).await;
            assert_eq!(system.alive(), [], "{what}, later");
            assert!(!port_open(d.router), "{what}");

            let id = d.ask("one", json!({})).await["id"].clone();
            tokio::time::sleep(Duration::from_millis(wait)).await;
            d.act("/api/lease/release", json!({"id": id})).await;
            let s = d.act("/api/server/start", json!({})).await;
            let left: Vec<u32> = system.alive().iter().map(|p| p.pid).collect();
            assert_eq!(json!(left), json!([s["pid"]]), "{what}: released");
            stop(&d).await;
        }
    }
}

/// The dashboard was killed after it started the server and before the pid was on record.
#[tokio::test]
async fn a_server_nobody_recorded_is_found_again() {
    let mut d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.act("/api/server/stop", json!({})).await;
    d.kill_dashboard();
    d.sql("INSERT OR REPLACE INTO kept(key, value) VALUES ('starting', '1')");
    d.fake(json!({"slow_start_ms": 1500}));
    let mut lost = std::process::Command::new(d.path(&program("fake-llama-server")))
        .args(["--host", "127.0.0.1", "--port", &d.router.to_string()])
        .args([
            "--models-preset",
            &d.path("models.ini").display().to_string(),
        ])
        .env("FAKE_LLAMA_CONFIG", d.path("fake.json"))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    d.launch().await;
    let s = d
        .state_where("the first reading", 15, |s| s["ready"] == true)
        .await;
    assert_eq!(
        (&s["server"]["phase"], &s["server"]["pid"]),
        (&json!("running"), &json!(lost.id()))
    );
    stop(&d).await;
    assert!(lost.try_wait().unwrap().is_some());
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

#[tokio::test]
async fn a_project_file_that_is_broken_at_the_wrong_moment_changes_nothing() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true\nauto_restart = true", "");
    let id = d.leased("one", json!({"ttl_s": 120})).await;
    d.write("projects/one.toml", "name = \"half a fi");
    let ask = json!({"model": "writer", "prompt": "a b", "max_tokens": 3});
    let to = d.url("/gw/one/v1/completions");
    let r = d.http.post(to).json(&ask).send().await.unwrap();
    assert_eq!(
        r.status(),
        200,
        "the role is known from when the lease began"
    );
    let pid = d.pid().await;
    kill(pid);
    d.state_where("repaired", 20, |s| {
        let h = &s["lease"]["holder"];
        h["id"] == *id && h["message"].to_string().contains("Restarted")
    })
    .await;
    // What a readable file says now counts.
    d.project("one", "allow_unattended = true\nauto_restart = false", "");
    kill(d.pid().await);
    d.lease_is(&id, "failed").await;
}

/// As when the graphics libraries are loaded for the first time.
#[tokio::test]
async fn a_model_that_opens_its_port_late_is_not_dead() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"late_port_ms": 7000}));
    d.act("/api/profile/apply", json!({"name": "small"})).await;
    let log = d.read("logs/launcher.log");
    assert!(!log.contains("died while loading"), "{log}");
}

/// The process of the closing model must not pass for that of the loading one.
#[cfg(unix)]
#[tokio::test]
async fn a_model_that_loads_while_another_closes_ends_with_its_server() {
    let freeze = |pid: u32| {
        let done = std::process::Command::new("kill")
            .args(["-STOP", &pid.to_string()])
            .status();
        assert!(done.unwrap().success());
    };
    let kids = |router: u64| -> Vec<u32> {
        let all = dash_platform::native().processes().unwrap();
        let of = all.values().filter(|p| u64::from(p.parent) == router);
        of.map(|p| p.pid).collect()
    };
    let d = Dash::new(json!({"models_max": 0})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.state_where("one", 5, |s| s["server"]["children"] == 1)
        .await;
    let router = d.pid().await;
    let a = kids(router)[0];
    freeze(a);
    d.act("/api/models/unload", json!({"model": A})).await;
    d.fake(json!({"load_ms": 30000}));
    let to = d.router_url("/models/load");
    let ask = d.http.post(to).json(&json!({"model": B}));
    ask.send().await.unwrap();
    d.until_status(B, "loading").await;
    d.state_where("both are known", 4, |s| s["server"]["children"] == 2)
        .await;
    let b = *kids(router).iter().find(|p| **p != a).unwrap();
    // So that it cannot end by itself.
    freeze(b);
    kill(router);
    d.state_where("crashed", 5, |s| s["server"]["phase"] == "crashed")
        .await;
    d.until("both have ended", 4, async || {
        !alive(a.into()) && !alive(b.into())
    })
    .await;
}

#[tokio::test]
async fn a_file_changed_twice_at_once_shows_its_last_state() {
    let d = Dash::new(json!({})).await;
    for i in 0..4 {
        d.project("one", "", &format!("description = \"a{i}\""));
        tokio::time::sleep(Duration::from_millis(170)).await;
        // As long as the first, so that only its time tells them apart.
        d.project("one", "", &format!("description = \"b{i}\""));
        let want = format!("b{i}");
        d.state_where("the last text", 4, |s| {
            s["projects"].to_string().contains(&want)
        })
        .await;
    }
}
