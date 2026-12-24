//! One card, many projects: who gets it, who waits, and what a user's button does to a project's run.
mod common;
use common::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const FREE: &str = "allow_unattended = true";

#[tokio::test]
async fn a_lease_from_asking_to_release() {
    let d = Dash::new(json!({})).await;
    d.project("one", FREE, "");
    let l = d
        .ask("one", json!({"name": "chapter 1", "ttl_s": 60}))
        .await;
    assert!(
        ["queued", "preparing"].contains(&l["status"].as_str().unwrap()),
        "{l}"
    );
    let id = l["id"].as_str().unwrap();
    let l = d.lease_is(id, "active").await;
    let s = d.state().await;
    assert_eq!(
        (&s["lease"]["holder"]["id"], &s["server"]["phase"]),
        (&json!(id), &json!("running"))
    );
    assert_eq!(
        (&s["run"]["id"], &s["run"]["name"], &s["run"]["status"]),
        (&l["run_id"], &json!("chapter 1"), &json!("active"))
    );
    assert_eq!(
        d.ask("one", json!({})).await["id"],
        id,
        "asking again gives the same lease"
    );
    d.act("/api/lease/renew", json!({"id": id})).await;
    assert_eq!(
        d.act("/api/lease/release", json!({"id": id})).await["ok"],
        true
    );
    assert_eq!(d.lease(id).await["status"], "released");
    let s = d.state().await;
    assert!(s["lease"]["holder"].is_null());
    assert_eq!(
        find(&s["models"], "id", A)["status"],
        "loaded",
        "models stay until someone needs the card"
    );
    d.fails("/api/lease/renew", json!({"id": id}), "over").await;
    for path in [
        "/api/lease/renew",
        "/api/lease/release",
        "/api/lease/allow",
        "/api/lease/deny",
    ] {
        assert_eq!(d.post(path, json!({"id": "nope"})).await.0, 404, "{path}");
        assert_eq!(d.post(path, json!({})).await.0, 400, "{path}");
    }
    assert_eq!(d.get("/api/lease?id=nope").await.0, 404);
    let run = l["run_id"].as_i64().unwrap();
    d.until("the run is closed", 5, async || {
        d.ok(&format!("/api/runs/{run}")).await["run"]["status"] == "finished"
    })
    .await;
}

#[tokio::test]
async fn many_projects_at_once_take_turns() {
    let d = Dash::new(json!({})).await;
    let names: Vec<String> = (0..8).map(|i| format!("p{i}")).collect();
    names.iter().for_each(|n| d.project(n, FREE, ""));
    let one = async |n: &String| {
        let id = d.ask(n, json!({})).await["id"]
            .as_str()
            .unwrap()
            .to_string();
        let l = d.lease_is(&id, "active").await;
        let holder = d.state().await["lease"]["holder"].clone();
        assert_eq!(
            holder["id"],
            json!(id),
            "someone else holds the card while {n} is active"
        );
        assert_eq!(d.lease(&id).await["status"], "active");
        d.act("/api/lease/release", json!({"id": id})).await;
        l["run_id"].as_i64().unwrap()
    };
    let mut runs = futures_util::future::join_all(names.iter().map(one)).await;
    runs.sort();
    runs.dedup();
    assert_eq!(runs.len(), 8, "one run each");
}

#[tokio::test]
async fn allow_deny_and_not_waiting() {
    let d = Dash::new(json!({})).await;
    d.project("shy", "", "");
    d.project("other", FREE, "");
    let id = d.ask("shy", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(d.lease(&id).await["status"], "needs_allow");
    assert_eq!(d.state().await["server"]["phase"], "stopped");
    // It does not block those behind it.
    let other = d.leased("other", json!({})).await;
    let r = d
        .act(
            "/api/lease",
            json!({"project": "shy", "profile": "p", "wait": false}),
        )
        .await["lease"]
        .clone();
    assert!(
        r["status"] == "refused" && r["message"].as_str().unwrap().contains("other"),
        "{r}"
    );
    // Allowed while the card is taken, it starts by itself once the card is free.
    d.act("/api/lease/allow", json!({"id": id})).await;
    assert_ne!(d.lease(&id).await["status"], "active");
    d.act("/api/lease/release", json!({"id": other})).await;
    d.lease_is(&id, "active").await;
    d.act("/api/lease/release", json!({"id": id})).await;
    let id = d.ask("shy", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    d.act("/api/lease/deny", json!({"id": id})).await;
    assert_eq!(d.lease(&id).await["status"], "refused");
    d.fails("/api/lease/allow", json!({"id": id}), "").await;
    d.fails(
        "/api/lease",
        json!({"project": "nobody", "profile": "p"}),
        "",
    )
    .await;
}

#[tokio::test]
async fn release_while_preparing_and_expiry_during_a_long_call() {
    let d = Dash::new(json!({})).await;
    d.project("one", FREE, "");
    d.project("two", FREE, "");
    d.fake(json!({"load_ms": 3000}));
    let id = d.ask("one", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    d.until("loading", 10, async || {
        d.model(A).await["status"] == "loading"
    })
    .await;
    let next = d.ask("two", json!({"ttl_s": 1})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    d.act("/api/lease/release", json!({"id": id})).await;
    d.fake(json!({"load_ms": 50, "gen_tps": 100}));
    d.lease_is(&next, "active").await;
    assert_eq!(
        d.lease(&id).await["status"],
        "released",
        "a released lease came back"
    );
    // 5 s of writing with a ttl of 1 s.
    let begun = Instant::now();
    let long = d.http.post(d.url("/gw/two/v1/completions"));
    let long = long
        .json(&json!({"model": "writer", "prompt": "a b", "max_tokens": 500, "ignore_eos": true}))
        .send();
    let look = async {
        while begun.elapsed() < Duration::from_millis(3500) {
            assert_eq!(
                d.lease(&next).await["status"],
                "active",
                "expired during its own call"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    let (answer, ()) = tokio::join!(async { long.await.unwrap().bytes().await }, look);
    answer.unwrap();
    d.lease_is(&next, "expired").await;
}

#[tokio::test]
async fn blocked_by_a_group() {
    let port = free_port();
    let mut d = Dash::new(
        json!({"watch_groups": {"sim": {"ports": [port], "names": {port.to_string(): "phi"}}}}),
    )
    .await;
    d.project("one", "allow_unattended = true\nblocked_by = [\"sim\"]", "");
    d.project(
        "typo",
        "allow_unattended = true\nblocked_by = [\"smi\"]",
        "",
    );
    d.other_server(port).await;
    let l = d.ask("one", json!({})).await;
    assert!(
        l["status"] == "refused" && l["message"].as_str().unwrap().contains(&port.to_string()),
        "{l}"
    );
    d.state_where("a wrong group is named", 8, |s| {
        s["notices"].to_string().contains("smi")
    })
    .await;
}

#[tokio::test]
async fn a_button_that_disturbs_a_project_asks_first() {
    let d = Dash::new(json!({})).await;
    d.project("one", FREE, "");
    d.project("two", FREE, "");
    let id = d.leased("one", json!({})).await;
    let asks: &[(&str, Value)] = &[
        ("/api/server/stop", json!({})),
        ("/api/models/load", json!({"model": B})),
        ("/api/models/unload", json!({"model": A})),
        ("/api/models/unload-all", json!({})),
        ("/api/models/settings", json!({"model": A, "ctx": 2048})),
        ("/api/profile/apply", json!({"name": "two/p"})),
        (
            "/api/bench/start",
            json!({"project": "two", "profile": "p", "model": A}),
        ),
    ];
    for (path, body) in asks {
        let (status, v) = d.post(path, body.clone()).await;
        assert!(
            status == 409 && v["needs_confirm"] == true && v["ok"] == false,
            "{path}: {status} {v}"
        );
        assert!(
            v["error"].as_str().unwrap().contains("one"),
            "{path} does not name the project: {v}"
        );
        assert_eq!(v["holder"], json!(id), "{path}: {v}");
        // Consent to end some other lease is none for this one.
        let mut body = body.clone();
        body["confirm"] = json!("l0-0");
        let (status, v) = d.post(path, body).await;
        assert_eq!((status, &v["holder"]), (409, &json!(id)), "{path}: {v}");
    }
    assert_eq!(d.lease(&id).await["status"], "active");
    // Starting what already runs disturbs nobody, and loading beside it is allowed once confirmed.
    assert_eq!(d.act("/api/server/start", json!({})).await["already"], true);
    d.act("/api/models/load", json!({"model": B, "confirm": true}))
        .await;
    assert_eq!(d.lease(&id).await["status"], "active");
    d.act("/api/server/stop", json!({"confirm": true})).await;
    let l = d.lease(&id).await;
    assert!(
        l["status"] == "failed" && l["message"].as_str().unwrap().contains("Stop"),
        "{l}"
    );
}

/// The question on the page may stay open for hours, and "yes" is an answer about the project it named.
#[tokio::test]
async fn a_yes_ends_only_the_lease_it_was_about() {
    let d = Dash::new(json!({})).await;
    d.project("one", FREE, "");
    d.project("two", FREE, "");
    let first = d.leased("one", json!({})).await;
    let (_, v) = d.post("/api/server/stop", json!({})).await;
    assert_eq!(v["holder"], json!(first));
    d.act("/api/lease/release", json!({"id": first})).await;
    let second = d.leased("two", json!({})).await;
    for (path, more) in [
        ("/api/server/stop", json!({})),
        ("/api/models/unload", json!({"model": A})),
        ("/api/models/unload-all", json!({})),
        ("/api/profile/apply", json!({"name": "one/p"})),
        (
            "/api/bench/start",
            json!({"project": "one", "profile": "p", "model": A}),
        ),
    ] {
        let mut body = more.clone();
        body["confirm"] = json!(first);
        let (status, v) = d.post(path, body).await;
        assert_eq!((status, &v["holder"]), (409, &json!(second)), "{path}: {v}");
        assert!(v["error"].as_str().unwrap().contains("two"), "{path}: {v}");
    }
    assert_eq!(d.lease(&second).await["status"], "active");
    let yes = json!({"model": A, "confirm": second});
    d.act("/api/models/unload", yes).await;
    let l = d.lease(&second).await;
    assert!(l["status"] == "failed" && l["message"].to_string().contains("unloaded"));
    // Nobody holds the card now, so an old yes harms nobody.
    d.act("/api/server/stop", json!({"confirm": second})).await;
}

/// An action that waits its turn behind a setup looks again at who has the card when its turn comes.
#[tokio::test]
async fn who_is_disturbed_is_asked_again_when_the_turn_comes() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"load_ms": 1500}));
    let load = async {
        let holder = async || d.state().await["lease"]["holder"].clone();
        d.until("the setup has begun", 8, async || !holder().await.is_null())
            .await;
        // Nobody asked for the card yet, so this goes into the queue without a question.
        let wait = d.post("/api/models/load", json!({"model": B}));
        let claim = async {
            tokio::time::sleep(Duration::from_millis(400)).await;
            d.ask("default", json!({"profile": "small2"})).await
        };
        tokio::join!(wait, claim)
    };
    let setup = d.act("/api/profile/apply", json!({"name": "small2"}));
    let (_, ((status, v), lease)) = tokio::join!(setup, load);
    assert_eq!((status, &v["holder"]), (409, &lease["id"]), "{v}");
    assert_ne!(d.model(B).await["status"], "loaded");
}

#[tokio::test]
async fn an_applied_profile_is_an_implicit_lease() {
    let d = Dash::new(json!({})).await;
    d.project("one", FREE, "");
    d.project("two", FREE, "");
    d.act("/api/profile/apply", json!({"name": "small"})).await;
    let h = d.state().await["lease"]["holder"].clone();
    assert_eq!(
        (&h["project"], &h["implicit"], &h["status"]),
        (&json!("default"), &json!(true), &json!("active"))
    );
    // A second setup by the same project needs no confirmation; another project's does.
    d.act("/api/profile/apply", json!({"name": "small2"})).await;
    assert_eq!(
        d.post("/api/profile/apply", json!({"name": "one/p"}))
            .await
            .0,
        409
    );
    // A project waits its turn.
    let id = d.ask("one", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(d.lease(&id).await["status"], "queued");
    // The old buttons work as before.
    d.load(B).await;
    d.act(
        "/api/profile/apply",
        json!({"name": "one/p", "confirm": true}),
    )
    .await;
    let s = d.state().await;
    assert_eq!(s["profile"]["active"], "p");
    assert_eq!(d.ok("/api/profile/ready?name=one/p").await["ready"], true);
    let l = d
        .act("/api/lease", json!({"project": "two", "profile": "two/p"}))
        .await["lease"]
        .clone();
    assert_eq!(
        (&l["status"], &l["profile"]),
        (&json!("queued"), &json!("p"))
    );
    d.act("/api/lease/deny", json!({"id": l["id"]})).await;
    assert_eq!(
        d.lease(l["id"].as_str().unwrap()).await["status"],
        "refused"
    );
}

#[tokio::test]
async fn leases_outlive_the_dashboard() {
    let mut d = Dash::new(json!({})).await;
    d.project("one", FREE, "");
    d.project("two", FREE, "");
    let id = d.leased("one", json!({})).await;
    let waits = d.ask("two", json!({})).await["id"]
        .as_str()
        .unwrap()
        .to_string();
    let run = d.lease(&id).await["run_id"].clone();
    // The state reaches the disk a moment after the page.
    tokio::time::sleep(Duration::from_millis(300)).await;
    d.relaunch().await;
    let l = d.lease(&id).await;
    assert_eq!((&l["status"], &l["run_id"]), (&json!("active"), &run));
    assert_eq!(d.lease(&waits).await["status"], "queued");
    assert_eq!(d.state().await["run"]["status"], "active");
    // The server dies while nobody looks.
    let pid = d.pid().await;
    d.kill_dashboard();
    kill(pid);
    d.launch().await;
    assert_eq!(d.lease(&id).await["status"], "failed");
    let r = d.ok(&format!("/api/runs/{run}")).await["run"].clone();
    assert_eq!(r["status"], "abandoned");
    d.lease_is(&waits, "active").await;
}

/// Every call keeps its run, and nothing is set up a second time, however soon the dashboard is killed.
#[tokio::test]
async fn a_kill_right_after_a_lease_is_ready() {
    for calls in [0, 1, 1] {
        let mut d = Dash::new(json!({})).await;
        d.project("one", FREE, "");
        let id = d.leased("one", json!({})).await;
        let run = d.lease(&id).await["run_id"].clone();
        for _ in 0..calls {
            d.generate(A, 5, 7).await;
        }
        d.relaunch().await;
        for _ in 0..3 {
            d.generate(A, 5, 7).await;
        }
        d.until("all rows", 5, async || {
            d.calls().await.len() == d.ledger().len()
        })
        .await;
        let l = d.lease(&id).await;
        assert_eq!((&l["status"], &l["run_id"]), (&json!("active"), &run));
        let rows = d.calls().await;
        assert!(rows.iter().all(|c| c["run_id"] == run), "{rows:#?}");
        // The one long answer is the setup's test generation.
        let mut wrote: Vec<u64> = rows
            .iter()
            .filter_map(|c| c["out_tokens"].as_u64())
            .collect();
        wrote.sort();
        let mut want = vec![7; 3 + calls];
        want.push(32);
        assert_eq!(wrote, want);
    }
}

/// Sends a whole request and leaves after `ms`, as a closed tab or a short time limit does.
async fn ask_and_leave(d: &Dash, path: &str, body: Value, ms: u64) {
    use tokio::io::AsyncWriteExt;
    let body = body.to_string();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Llama-Dash: 1\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        d.port,
        body.len()
    );
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", d.port))
        .await
        .unwrap();
    c.write_all((head + &body).as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(ms)).await;
    let mut early = [0; 400];
    if let Ok(n) = c.try_read(&mut early) {
        let said = String::from_utf8_lossy(&early[..n]);
        panic!("{path} was over before the client left: {said}");
    }
}

#[tokio::test]
async fn an_apply_whose_client_left_does_not_keep_the_card() {
    // Left at once, while the run is being opened, and in the middle of the setup.
    for (ms, min_tps, ends) in [
        (700, 100_000, "failed"),
        (3, 100_000, "failed"),
        (3, 1, "active"),
    ] {
        let d = Dash::new(json!({})).await;
        d.fake(json!({"load_ms": 1000}));
        d.project("one", FREE, "");
        let toml = d.read("projects/one.toml");
        let toml = toml.replace("slots = 1", &format!("slots = 1, min_tps = {min_tps}"));
        d.write("projects/one.toml", &toml);
        d.project("two", FREE, "");
        // On a busy PC a client can be gone before its request is read. Then nothing begins, and it asks again.
        let mut began = false;
        for _ in 0..10 {
            ask_and_leave(&d, "/api/profile/apply", json!({"name": "one/p"}), ms).await;
            let left = Instant::now();
            while !began && left.elapsed() < Duration::from_secs(8) {
                began = d.end_of_log().contains("one/p");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            if began {
                break;
            }
        }
        assert!(began, "no request arrived");
        d.until("the setup is over", 15, async || {
            let h = d.state().await["lease"]["holder"].clone();
            match ends {
                "active" => h["status"] == "active",
                _ => h.is_null(),
            }
        })
        .await;
        if ends == "failed" {
            let id = d.ask("two", json!({"ttl_s": 60})).await["id"].clone();
            d.lease_is(id.as_str().unwrap(), "active").await;
        }
    }
}

#[tokio::test]
async fn an_action_goes_on_when_its_client_leaves() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"load_ms": 600}));
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    let ask = json!({"model": A, "ctx": 2048, "slots": 1});
    ask_and_leave(&d, "/api/models/settings", ask, 150).await;
    d.until("the new settings are in use", 10, async || {
        let m = d.model(A).await;
        m["status"] == "loaded" && m["ctx"] == 2048
    })
    .await;
    ask_and_leave(&d, "/api/server/stop", json!({}), 20).await;
    d.state_where("stopped", 8, |s| s["server"]["phase"] == "stopped")
        .await;
}

#[test]
fn a_call_keeps_the_card_as_long_as_it_moves() {
    in_own_process(
        "a_call_keeps_the_card_as_long_as_it_moves",
        moving_and_frozen(),
    );
}

async fn moving_and_frozen() {
    let d = Dash::folder(json!({}));
    d.project("one", FREE, "");
    d.inside(|o| o.silence_s = 3.0, dash_platform::native())
        .await;
    let body = json!({"model": A, "prompt": "a b c", "max_tokens": 500, "ignore_eos": true});
    for to in [
        d.router_url("/v1/completions"),
        d.url("/gw/one/v1/completions"),
    ] {
        // A token every 2 s, or the first one only. The model says that it is busy, both times.
        for (tps, stays) in [(0.5, true), (0.0001, false)] {
            fake_here(json!({"load_ms": 50, "gen_tps": 400}));
            let id = d.leased("one", json!({"ttl_s": 2})).await;
            fake_here(json!({"load_ms": 50, "gen_tps": tps}));
            let call = tokio::spawn(d.http.post(&to).json(&body).send());
            d.until("the model is busy", 2, async || {
                d.model(A).await["stats"]["busy"] == 1
            })
            .await;
            tokio::time::sleep(Duration::from_millis(7500)).await;
            let (l, m) = (d.lease(&id).await, d.model(A).await);
            assert_eq!(m["stats"]["busy"], 1);
            let want = if stays { "active" } else { "expired" };
            assert_eq!(l["status"], want, "{to} at {tps} tokens/s: {l}");
            call.abort();
            d.act("/api/lease/release", json!({"id": id})).await;
            d.until("the call is over", 5, async || {
                d.model(A).await["stats"]["busy"] == 0
            })
            .await;
        }
    }
}

#[tokio::test]
async fn after_stop_nothing_waiting_starts_by_itself() {
    let mut d = Dash::new(json!({})).await;
    for p in ["one", "two", "three", "four"] {
        d.project(p, FREE, "");
    }
    d.leased("one", json!({})).await;
    let mut ids = vec![];
    for p in ["two", "three"] {
        ids.push(
            d.ask(p, json!({})).await["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    d.act("/api/server/stop", json!({"confirm": true})).await;
    let status = async |d: &Dash, id: &str| d.lease(id).await["status"].clone();
    for _ in 0..12 {
        for id in &ids {
            assert_eq!(status(&d, id).await, "needs_allow");
        }
        assert_eq!(d.state().await["server"]["phase"], "stopped");
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    // One that is asked for now follows the usual rules, and its end does not free the others.
    let release = async |d: &Dash, id: &str| {
        d.act("/api/lease/release", json!({"id": id})).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
    };
    let four = d.leased("four", json!({})).await;
    release(&d, &four).await;
    assert_eq!(status(&d, &ids[0]).await, "needs_allow");
    // An Allow is for one lease.
    d.act("/api/lease/allow", json!({"id": ids[0]})).await;
    d.lease_is(&ids[0], "active").await;
    release(&d, &ids[0]).await;
    assert_eq!(status(&d, &ids[1]).await, "needs_allow");
    d.relaunch().await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(status(&d, &ids[1]).await, "needs_allow");
    // Start is for all.
    d.act("/api/server/start", json!({})).await;
    d.lease_is(&ids[1], "active").await;
}

#[tokio::test]
async fn a_lease_lives_a_day_at_most() {
    let d = Dash::new(json!({})).await;
    d.project("one", "", "");
    let ask = |ttl: u64| json!({"project": "one", "profile": "p", "ttl_s": ttl});
    let (status, no) = d.post("/api/lease", ask(86_401)).await;
    assert_eq!((status, &no["ok"]), (400, &json!(false)), "{no}");
    assert!(no["error"].as_str().unwrap().contains("86400"), "{no}");
    assert_eq!(d.state().await["lease"]["queue"], json!([]));
    let yes = d.act("/api/lease", ask(86_400)).await;
    assert_eq!(yes["lease"]["ttl_s"], 86_400);
}
