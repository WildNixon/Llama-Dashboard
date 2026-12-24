//! The checks of `test_dashboard.py` that do not need a real card or real models.
use dash_test::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[tokio::test]
async fn t00_stopped_state() {
    let d = Dash::new(json!({})).await;
    let s = d.state().await;
    assert_eq!(s["server"]["phase"], "stopped");
    let ids: Vec<&str> = s["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["missing-model", A, B, C]);
    assert_eq!(find(&s["models"], "id", "missing-model")["missing"], true);
    assert_eq!(find(&s["models"], "id", C)["vision"], true);
    d.fails("/api/models/load", json!({"model": A}), "not running")
        .await;
    assert_eq!(d.act("/api/server/stop", json!({})).await["already"], true);
    assert_eq!(d.ok("/api/ping").await["app"], "llama-dashboard");
}

#[tokio::test]
async fn t01_security() {
    let d = Dash::new(json!({})).await;
    let send = |path: &'static str, headers: &'static [(&str, &str)], post: bool| {
        let r = if post {
            d.http.post(d.url(path))
        } else {
            d.http.get(d.url(path))
        };
        let r = headers.iter().fold(r, |r, (k, v)| r.header(*k, *v));
        async move { r.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(send("/api/server/start", &[], true).await, 403);
    let foreign = &[("X-Llama-Dash", "1"), ("Origin", "http://evil.example")];
    assert_eq!(send("/api/server/start", foreign, true).await, 403);
    assert_eq!(
        send("/api/state", &[("Host", "evil.example")], false).await,
        403
    );
    assert_eq!(
        send("/gw/default/v1/models", &[("Host", "evil.example")], false).await,
        403
    );
    assert_eq!(
        send(
            "/gw/default/v1/completions",
            &[("Origin", "http://evil.example")],
            true
        )
        .await,
        403
    );
    assert_eq!(send("/api/nothing", &[], false).await, 404);
    assert_eq!(
        send("/api/server/start", &[], false).await,
        404,
        "a GET on a POST path"
    );
    let r = d
        .http
        .post(d.url("/api/server/start"))
        .header("X-Llama-Dash", "1")
        .body("[1]")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    assert_eq!(r.json::<Value>().await.unwrap()["ok"], false);
    assert_eq!(d.state().await["server"]["phase"], "stopped");
}

#[tokio::test]
async fn t02_t03_start_once_whoever_asks() {
    let d = Dash::new(json!({})).await;
    let r = d.act("/api/server/start", json!({})).await;
    assert_eq!(r["already"], false);
    let s = d.state().await;
    assert_eq!(
        (&s["server"]["phase"], &s["server"]["pid"]),
        (&json!("running"), &r["pid"])
    );
    assert_eq!(
        d.http
            .get(d.router_url("/health"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    let start = || d.act("/api/server/start", json!({}));
    for again in [
        start().await,
        start().await,
        tokio::join!(start(), start(), start()).2,
    ] {
        assert_eq!(
            (&again["already"], &again["pid"]),
            (&json!(true), &r["pid"])
        );
    }
}

#[tokio::test]
async fn t04_t05_t06_load_and_activity() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    let s = d.state().await;
    let m = find(&s["models"], "id", A);
    assert_eq!(
        (&m["stats"]["slots_ok"], &m["activity"]),
        (&json!(true), &json!("idle"))
    );
    d.state_where("one child", 5, |s| s["server"]["children"] == 1)
        .await;
    assert_eq!(
        d.act("/api/models/load", json!({"model": A})).await["already"],
        true
    );

    let mut readings = vec![];
    // One call takes 3 s. A test machine that pauses for a while may miss most of one, so there can be a second and third.
    for _ in 0..3 {
        let run = d.generate(A, 50, 1200);
        tokio::pin!(run);
        loop {
            tokio::select! {
                r = &mut run => { assert_eq!(r.0, 200); break }
                () = tokio::time::sleep(Duration::from_millis(100)) => {
                    let m = d.model(A).await;
                    let st = &m["stats"];
                    if st["busy"] == 1 {
                        // Not always the first: a later call may get another slot.
                        let slot = st["slots"].as_array().unwrap().iter().find(|s| s["busy"] == true).unwrap();
                        let number = |v: &Value| v.as_f64().unwrap();
                        readings.push((m["activity"].as_str().unwrap().to_string(), number(&st["tps_live"]),
                            number(&slot["decoded"]), number(&slot["ctx_used"])));
                    }
                }
            }
        }
        if readings.len() > 5 {
            break;
        }
    }
    assert!(readings.len() > 5, "never seen busy: {readings:?}");
    assert!(
        readings.iter().all(|r| match r.0.as_str() {
            "reading" => r.2 == 0.0,
            "generating" => r.2 > 0.0 && r.1 > 1.0,
            _ => false,
        }),
        "a speed of 0 is only right while the prompt is read: {readings:?}"
    );
    assert!(
        readings.iter().any(|r| r.0 == "generating" && r.3 > 100.0),
        "{readings:?}"
    );
    let s = d
        .state_where("idle again with token totals", 10, |s| {
            let st = &find(&s["models"], "id", A)["stats"];
            st["busy"] == 0 && st["tokens_out"].as_u64() >= Some(1200)
        })
        .await;
    assert!(
        find(&s["models"], "id", A)["stats"]["tps_avg"]
            .as_f64()
            .unwrap()
            > 1.0
    );
    // Watching never loads a model.
    for id in [B, C] {
        assert_eq!(d.model(id).await["status"], "unloaded");
    }
}

#[tokio::test]
async fn t07_t08_eviction_and_unload() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.load(B).await;
    assert_eq!(d.model(A).await["status"], "loaded");
    d.load(C).await;
    let s = d
        .state_where("two loaded after eviction", 20, |s| {
            let of = |st: &str| {
                s["models"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|m| m["status"] == st)
                    .count()
            };
            of("loaded") == 2
                && of("loading") + of("unloading") == 0
                && s["server"]["children"] == 2
        })
        .await;
    assert_eq!(find(&s["models"], "id", C)["vision"], true);
    d.act("/api/models/unload", json!({"model": C})).await;
    assert!(["unloading", "unloaded"].contains(&d.model(C).await["status"].as_str().unwrap()));
    d.until_status(C, "unloaded").await;
    assert_eq!(
        d.act("/api/models/unload", json!({"model": C})).await["already"],
        true
    );
    d.act("/api/models/unload-all", json!({})).await;
    let s = d
        .state_where("everything unloaded", 20, |s| {
            s["models"]
                .as_array()
                .unwrap()
                .iter()
                .all(|m| m["status"] == "unloaded")
                && s["server"]["children"] == 0
        })
        .await;
    assert_eq!(s["server"]["phase"], "running");
}

#[tokio::test]
async fn t09_bad_models() {
    let d = Dash::new(json!({})).await;
    let pid = d.act("/api/server/start", json!({})).await["pid"].clone();
    d.act("/api/models/load", json!({"model": "missing-model"}))
        .await;
    d.until_status("missing-model", "failed").await;
    d.fails(
        "/api/models/load",
        json!({"model": "no-such-id"}),
        "models.ini",
    )
    .await;
    assert_eq!(d.post("/api/models/load", json!({})).await.0, 400);
    assert_eq!(d.state().await["server"]["pid"], pid);
    d.load(A).await;
}

#[tokio::test]
async fn a_loader_that_dies_unnoticed_is_shown_as_failed() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"die_load": [A]}));
    d.act("/api/server/start", json!({})).await;
    d.act("/api/models/load", json!({"model": A})).await;
    d.until_status(A, "failed").await;
    let r = d
        .fails("/api/profile/apply", json!({"name": "small"}), A)
        .await;
    assert!(r["error"].as_str().unwrap().contains("loading"), "{r}");
}

#[tokio::test]
async fn t10_crash_and_recover() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.state_where("one child", 5, |s| s["server"]["children"] == 1)
        .await;
    let pid = d.pid().await;
    let port = d.model(A).await["port"].as_u64().unwrap() as u16;
    kill(pid);
    let s = d
        .state_where("crash detected", 10, |s| s["server"]["phase"] == "crashed")
        .await;
    assert!(!s["server"]["message"].as_str().unwrap().is_empty());
    d.until("the orphaned model process is gone", 10, async || {
        !port_open(port)
    })
    .await;
    assert!(
        s["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["status"] == "unloaded")
    );
    let r = d.act("/api/server/start", json!({})).await;
    assert!(r["already"] == false && r["pid"] != pid);
}

#[tokio::test]
async fn t11_restart_of_the_dashboard_adopts() {
    let mut d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    let pid = d.pid().await;
    d.kill_dashboard();
    assert!(alive(pid));
    d.launch().await;
    let s = d.state().await;
    assert_eq!(
        (&s["server"]["phase"], &s["server"]["pid"]),
        (&json!("running"), &json!(pid))
    );
    assert_eq!(find(&s["models"], "id", A)["status"], "loaded");
    assert_eq!(s["calls_exact"], true);
    let second = d.command(&[]).output().unwrap();
    assert!(second.status.success());
    assert!(String::from_utf8_lossy(&second.stdout).contains("already running"));
}

#[tokio::test]
async fn t12_watched() {
    let mut d = Dash::new(json!({})).await;
    let own = d.act("/api/server/start", json!({})).await["pid"].clone();
    let [w1, w2] = d.watched;
    let sim = d.other_server(w1).await;
    let row = |s: &Value, p: u16| {
        s["watched"]
            .as_array()
            .unwrap()
            .iter()
            .find(|w| w["port"] == p)
            .unwrap()
            .clone()
    };
    let s = d
        .state_where("the watched server is seen", 10, |s| {
            let w = row(s, w1);
            w["llama"] == true && w["model"].is_string() && w["stats"]["slots_ok"] == true
        })
        .await;
    let w = row(&s, w1);
    assert_eq!(
        (&w["model"], &w["pid"], &w["name"]),
        (&json!("model-b.gguf"), &json!(sim), &json!("sim"))
    );
    assert_eq!(w["group"], "watched");
    let body = json!({"prompt": "a b c", "n_predict": 1200, "ignore_eos": true});
    let mut run = tokio::spawn(
        d.http
            .post(format!("http://127.0.0.1:{w1}/completion"))
            .json(&body)
            .send(),
    );
    let mut seen = false;
    while !seen {
        tokio::select! { _ = &mut run => break, () = tokio::time::sleep(Duration::from_millis(100)) => {} }
        let st = row(&d.state().await, w1)["stats"].clone();
        seen = st["busy"] == 1 && st["tps_live"].as_f64().unwrap() > 1.0;
    }
    assert!(seen, "never saw the watched server generating");

    let foreign = std::net::TcpListener::bind(("127.0.0.1", w2)).unwrap();
    let s = d
        .state_where("a foreign listener is seen", 10, |s| {
            row(s, w2)["up"] == true
        })
        .await;
    assert_eq!(row(&s, w2)["llama"], false);
    d.fails("/api/watched/stop", json!({"port": w2}), "not llama-server")
        .await;
    drop(foreign);
    d.fails(
        "/api/watched/stop",
        json!({"port": d.router}),
        "not a watched port",
    )
    .await;
    assert_eq!(d.post("/api/watched/stop", json!({})).await.0, 400);
    assert_eq!(
        d.act("/api/watched/stop", json!({"port": w1})).await["already"],
        false
    );
    assert!(!alive(sim));
    d.state_where("shown as off", 10, |s| row(s, w1)["up"] == false)
        .await;
    assert_eq!(
        d.act("/api/watched/stop", json!({"port": w1})).await["already"],
        true
    );
    assert_eq!(d.state().await["server"]["pid"], own);
}

#[tokio::test]
async fn t13_rescan() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.write("models/brand-new-model.gguf", "");
    assert_eq!(
        d.act("/api/models/rescan", json!({})).await["added"],
        json!(["brand-new-model"])
    );
    assert_eq!(
        d.act("/api/models/rescan", json!({})).await["added"],
        json!([])
    );
    let ini = d.read("models.ini");
    assert_eq!(ini.matches("[brand-new-model]").count(), 1);
    assert!(ini.contains("; keep this comment"));
    d.load("brand-new-model").await;
}

#[tokio::test]
async fn t14_stop() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.load(B).await;
    let pid = d.pid().await;
    let ports: Vec<u16> = [d.model(A).await, d.model(B).await]
        .iter()
        .map(|m| m["port"].as_u64().unwrap() as u16)
        .collect();
    assert_eq!(d.act("/api/server/stop", json!({})).await["already"], false);
    assert!(!alive(pid) && !port_open(d.router) && ports.iter().all(|p| !port_open(*p)));
    let s = d.state().await;
    assert_eq!(s["server"]["phase"], "stopped");
    assert!(
        s["models"]
            .as_array()
            .unwrap()
            .iter()
            .all(|m| m["status"] == "unloaded")
    );
    assert_eq!(d.act("/api/server/stop", json!({})).await["already"], true);
}

#[tokio::test]
async fn t15_port_conflict() {
    let d = Dash::new(json!({})).await;
    let _taken = std::net::TcpListener::bind(("127.0.0.1", d.router)).unwrap();
    let begun = Instant::now();
    d.fails("/api/server/start", json!({}), "in use").await;
    assert!(begun.elapsed() < Duration::from_secs(8));
    assert_eq!(d.state().await["server"]["phase"], "stopped");
}

#[tokio::test]
async fn t16_bad_exe_then_quick_cycles() {
    let mut d = Dash::folder(json!({"server_exe": "/nowhere/llama-server"}));
    d.launch().await;
    d.fails("/api/server/start", json!({}), "not found").await;
    let mut cfg: Value = serde_json::from_str(&d.read("config.json")).unwrap();
    cfg["server_exe"] = json!(d.path(&program("fake-llama-server")));
    d.write("config.json", &cfg.to_string());
    d.relaunch().await;
    for _ in 0..3 {
        d.act("/api/server/start", json!({})).await;
        d.act("/api/server/stop", json!({})).await;
    }
    assert_eq!(d.state().await["server"]["phase"], "stopped");
}

#[tokio::test]
async fn t17_profiles() {
    let mut d = Dash::new(json!({})).await;
    let p = d.ok("/api/profiles").await;
    let names: Vec<&str> = p["profiles"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        (names, &p["active"]),
        (vec!["small", "small2", "bad", "broken"], &Value::Null)
    );
    for (name, want) in [
        ("nope", "no profile"),
        ("bad", "models.ini"),
        ("broken", "missing"),
    ] {
        d.fails("/api/profile/apply", json!({"name": name}), want)
            .await;
    }
    assert_eq!(
        d.state().await["server"]["phase"],
        "stopped",
        "a refused profile changed the server"
    );

    let r = d.act("/api/profile/apply", json!({"name": "small"})).await;
    assert_eq!(r["restarted"], true);
    let rec = &r["record"];
    let s = d.state().await;
    let pid = d.pid().await;
    assert_eq!(
        (&rec["ready"], &rec["server"]["pid"]),
        (&json!(true), &json!(pid))
    );
    assert_eq!(rec["server"]["pid_is_listener"], true);
    let row = |rec: &Value, id| {
        let m = find(&rec["models"], "id", id);
        (m["ctx"].as_u64().unwrap(), m["slots"].as_u64().unwrap())
    };
    assert_eq!((row(rec, A), row(rec, B)), ((4096, 1), (6144, 2)));
    let a = find(&rec["models"], "id", A);
    assert_eq!(
        (&a["role"], &a["listed_in_v1_models"], &a["test"]["ok"]),
        (&json!("writer"), &json!(true), &json!(true))
    );
    assert!(rec["server"]["build"].is_string() && rec["server"]["command"].is_array());
    let file = std::path::Path::new(rec["file"].as_str().unwrap());
    assert!(file.is_file() && d.path("logs/last_profile_apply.json").is_file());
    assert_eq!(
        (&s["profile"]["active"], &s["profile"]["check"]["ready"]),
        (&json!("small"), &json!(true))
    );
    assert_eq!(s["server"]["step"], "");

    assert_eq!(d.generate(A, 10, 300).await.0, 200);
    let s = d
        .state_where("the call is recorded", 5, |s| {
            s["calls"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["model"] == A && c["out_tokens"] == 300)
        })
        .await;
    let call = s["calls"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["out_tokens"] == 300)
        .unwrap();
    assert!(call["gen_s"].as_f64().unwrap() > 0.0 && call["gen_tps"].as_f64().unwrap() > 1.0);
    assert_eq!(
        (&call["profile"], &call["project"]),
        (&json!("small"), &json!("default"))
    );
    assert!(d.calls().await.iter().any(|c| c["out_tokens"] == 300));

    // Applied again: nothing restarts, also after someone loaded another model by hand.
    let r = d.act("/api/profile/apply", json!({"name": "small"})).await;
    assert_eq!(
        (&r["restarted"], &r["record"]["server"]["pid"]),
        (&json!(false), &json!(pid))
    );
    d.load(C).await;
    let r = d.act("/api/profile/apply", json!({"name": "small"})).await;
    assert_eq!(r["restarted"], false);
    let s = d.state().await;
    let status = |id| find(&s["models"], "id", id)["status"].clone();
    assert_eq!(
        (status(A), status(B), status(C)),
        (json!("loaded"), json!("loaded"), json!("unloaded"))
    );

    let r = d.act("/api/profile/apply", json!({"name": "small2"})).await;
    let pid2 = d.pid().await;
    assert!(r["restarted"] == true && pid2 != pid && !alive(pid));
    assert_eq!(
        (row(&r["record"], A).0, row(&r["record"], C).0),
        (8192, 4096)
    );
    assert_eq!(d.ok("/api/profile/ready").await["ready"], true);
    let other = d.ok("/api/profile/ready?name=small").await;
    assert!(other["ready"] == false && !other["problems"].as_array().unwrap().is_empty());

    let sim = d.other_server(d.watched[0]).await;
    d.fails(
        "/api/profile/apply",
        json!({"name": "small"}),
        "GPU to itself",
    )
    .await;
    let s = d.state().await;
    assert_eq!(
        (&s["server"]["pid"], &s["profile"]["active"]),
        (&json!(pid2), &json!("small2"))
    );
    let ready = d.ok("/api/profile/ready").await;
    assert!(
        ready["warnings"].to_string().contains("sharing the GPU"),
        "{ready}"
    );
    kill(sim);

    d.relaunch().await;
    let s = d.state().await;
    assert_eq!(
        (&s["server"]["pid"], &s["profile"]["active"]),
        (&json!(pid2), &json!("small2"))
    );
    assert_eq!(d.ok("/api/profile/ready").await["ready"], true);
    d.act("/api/server/stop", json!({})).await;
    assert_eq!(d.state().await["profile"]["active"], Value::Null);
    d.act("/api/server/start", json!({})).await;
    assert_eq!(d.state().await["profile"]["active"], Value::Null);
    assert_eq!(d.ok("/api/profile/ready").await["ready"], false);
}

#[tokio::test]
async fn t18_settings() {
    let d = Dash::new(json!({})).await;
    let set = |id: &str, ctx: u64, slots: Value| json!({"model": id, "ctx": ctx, "slots": slots});
    const PATH: &str = "/api/models/settings";
    assert_eq!(d.act(PATH, set(A, 2048, json!(2))).await["applied"], false);
    let m = d.model(A).await;
    assert_eq!((&m["ctx"], &m["slots_conf"]), (&json!(2048), &json!(2)));
    for (id, ctx, slots) in [
        (A, 100, json!(1)),
        (A, 4096, json!(99)),
        (A, 4096, json!("x")),
        ("no-such", 4096, json!(1)),
    ] {
        d.fails(PATH, set(id, ctx, slots), "").await;
    }
    assert_eq!(d.post(PATH, json!({"ctx": 4096})).await.0, 400);
    d.act(PATH, set("*", 4096, json!("auto"))).await;
    let s = d.state().await;
    assert_eq!(s["defaults"], json!({"ctx": 4096, "slots": null}));
    let conf = |id| {
        let m = find(&s["models"], "id", id);
        (m["ctx"].clone(), m["slots_conf"].clone())
    };
    assert_eq!(
        (conf(B), conf(A)),
        ((json!(4096), Value::Null), (json!(2048), json!(2)))
    );

    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.load(B).await;
    assert_eq!(
        (d.slots(A).await, d.slots(B).await),
        (vec![2048, 2048], vec![4096; 4])
    );
    let b_port = d.model(B).await["port"].clone();
    let r = d.act(PATH, set(A, 3072, json!(1))).await;
    assert_eq!((&r["applied"], &r["reloaded"]), (&json!(true), &json!([A])));
    assert_eq!(d.slots(A).await, [3072]);
    let b = d.model(B).await;
    assert_eq!(
        (&b["status"], &b["port"]),
        (&json!("loaded"), &b_port),
        "B was disturbed by A's edit"
    );
    d.act(PATH, set(A, 4096, json!("auto"))).await;
    assert_eq!(d.slots(A).await, [4096; 4]);
    assert_eq!(
        d.act(PATH, set(C, 4096, json!(1))).await["reloaded"],
        json!([])
    );
    assert_eq!(d.model(C).await["status"], "unloaded");

    d.act("/api/profile/apply", json!({"name": "small"})).await;
    let pid = d.pid().await;
    let r = d.act(PATH, set(B, 5120, json!(1))).await;
    assert_eq!(r["reloaded"], json!([B]));
    assert!(r["note"].as_str().unwrap().contains("small"));
    assert_eq!(d.slots(B).await, [5120]);
    let saved = |d: &Dash| {
        let v: Value = serde_json::from_str(&d.read("profiles.json")).unwrap();
        find(&v["small"]["models"], "id", B)
    };
    assert_eq!(
        (&saved(&d)["ctx"], &saved(&d)["slots"]),
        (&json!(5120), &json!(1))
    );
    assert_eq!(d.ok("/api/profile/ready").await["ready"], true);
    let r = d.act("/api/profile/apply", json!({"name": "small"})).await;
    assert_eq!(
        (&r["restarted"], d.pid().await, d.slots(B).await),
        (&json!(false), pid, vec![5120])
    );
    d.act(PATH, set(B, 4096, json!("auto"))).await;
    assert!(saved(&d)["ctx"] == 4096 && saved(&d).get("slots").is_none());
    assert_eq!(d.slots(B).await, [4096; 4]);
}

#[tokio::test]
async fn pages_versions_and_a_foreign_port() {
    let d = Dash::new(json!({})).await;
    let page = |path: &str| d.http.get(d.url(path)).send();
    let first = page("/").await.unwrap();
    // The page is there only when it was built before this program.
    if let Some(policy) = first.headers().get("content-security-policy") {
        assert!(policy.to_str().unwrap().starts_with("default-src 'none'"));
        let wasm = page("/dash-ui_bg.wasm").await.unwrap();
        assert_eq!(wasm.headers()["content-type"], "application/wasm");
    }
    assert!(first.text().await.unwrap().contains("Llama"));
    let classic = page("/classic").await.unwrap().bytes().await.unwrap();
    assert_eq!(classic, include_bytes!("../../../index.html")[..]);
    let version = d.command(&["--version"]).output().unwrap();
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("llama-dash "));
    let d2 = Dash::folder(json!({}));
    let _taken = std::net::TcpListener::bind(("127.0.0.1", d2.port)).unwrap();
    // The holder of the port never answers, so this takes as long as our patience.
    assert_eq!(d2.command(&[]).output().unwrap().status.code(), Some(2));
    let import = d2.command(&["import"]).output().unwrap();
    assert!(import.status.success() && d2.path("projects/imported.toml").is_file());
}
