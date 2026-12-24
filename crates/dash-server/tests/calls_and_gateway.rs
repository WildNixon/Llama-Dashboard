//! Every call once, whatever happens around it, and the gateway's bytes unchanged.
mod common;
use common::*;
use futures_util::{StreamExt, future::join_all};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Duration};

/// Model, how it ended, and new prompt tokens, reused ones and output of every call, sorted.
type Truth = Vec<(String, String, [u64; 3])>;

fn rows(calls: &[Value], keys: [&str; 3]) -> Truth {
    let text = |c: &Value, k: &str| c[k].as_str().unwrap().to_string();
    let mut out: Truth = calls
        .iter()
        .map(|c| {
            (
                text(c, "model"),
                text(c, "status"),
                // The log cannot tell the counts of a call that broke off, and the row must say so.
                if ["cancelled", "error"].contains(&c["status"].as_str().unwrap()) {
                    assert_ne!(c["tokens_known"], true, "{c}");
                    [0; 3]
                } else {
                    assert_ne!(c["tokens_known"], false, "{c}");
                    keys.map(|k| c[k].as_u64().unwrap())
                },
            )
        })
        .collect();
    out.sort();
    out
}

fn truth(d: &Dash) -> Truth {
    rows(&d.ledger(), ["prompt", "reused", "out"])
}

async fn seen(d: &Dash) -> Truth {
    rows(
        &d.calls().await,
        ["prompt_tokens", "reused_tokens", "out_tokens"],
    )
}

async fn agree(d: &Dash, what: &str) {
    d.until(&format!("rows and ledger agree: {what}"), 10, async || {
        seen(d).await == truth(d)
    })
    .await;
    // And stay that way: nothing is added twice afterwards.
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(seen(d).await, truth(d), "{what}");
    let calls = d.calls().await;
    let ids: std::collections::HashSet<i64> =
        calls.iter().map(|c| c["id"].as_i64().unwrap()).collect();
    assert_eq!(ids.len(), calls.len());
}

async fn both_builds(run: impl AsyncFn(&str)) {
    for build in ["b9524", "b13681"] {
        run(build).await;
    }
}

#[tokio::test]
async fn every_call_once_also_while_closed_and_after_rotation() {
    both_builds(async |build| {
        let mut d = Dash::folder(json!({"log_max_mb": 0.01}));
        d.fake(json!({"build": build}));
        d.launch().await;
        d.act("/api/profile/apply", json!({"name": "small"})).await;
        // More at once than there are slots.
        join_all(
            (0..12u64).map(|i| d.generate(if i % 3 == 0 { A } else { B }, 5 + i as usize, 20 + i)),
        )
        .await;
        agree(&d, "many at once").await;
        d.kill_dashboard();
        join_all((0..5u64).map(|i| d.generate(B, 9, 50 + i))).await;
        d.launch().await;
        agree(&d, "made while the dashboard was closed").await;
        let calls = d.calls().await;
        let late: Vec<&Value> = calls.iter().filter(|c| c["caught_up"] == true).collect();
        assert_eq!(late.len(), 5, "{build}");
        assert!(late.iter().all(|c| c["out_tokens"].as_u64() >= Some(50)));
        d.relaunch().await;
        agree(&d, "after another restart of the dashboard").await;
        // A new server start sets the big log aside.
        d.act("/api/server/stop", json!({})).await;
        d.act("/api/server/start", json!({})).await;
        assert!(std::fs::read_dir(d.path("logs")).unwrap().count() > 1);
        d.load(A).await;
        d.generate(A, 5, 33).await;
        agree(&d, "after the log was rotated").await;
        assert_eq!(d.state().await["calls_exact"], true);
    })
    .await;
}

#[tokio::test]
async fn refused_and_cancelled_calls() {
    both_builds(async |build| {
        let d = Dash::new(json!({})).await;
        d.fake(json!({"build": build, "gen_tps": 50}));
        d.act("/api/profile/apply", json!({"name": "small"})).await;
        assert_eq!(d.generate(A, 5000, 10).await.0, 400);
        d.until("the refusal is a row", 2, async || {
            let calls = d.calls().await;
            calls.iter().any(|c| {
                c["status"] == "rejected"
                    && c["model"] == A
                    && !c["reason"].as_str().unwrap_or_default().is_empty()
            })
        })
        .await;
        let _ = tokio::time::timeout(Duration::from_millis(800), d.generate(A, 5, 2000)).await;
        d.until("the cancelled call is a row", 5, async || {
            d.calls().await.iter().any(|c| c["status"] == "cancelled")
        })
        .await;
        let only = d.ok("/api/calls?status=rejected").await["calls"]
            .as_array()
            .unwrap()
            .len();
        assert_eq!(only, 1);
        assert_eq!(d.get("/api/calls?status=odd").await.0, 400);
        // Paging: before an id gives the ones just before it.
        let all = d.calls().await;
        let last = all.last().unwrap()["id"].as_i64().unwrap();
        let page = d.ok(&format!("/api/calls?n=2&before={last}")).await["calls"].clone();
        assert_eq!(
            page.as_array().unwrap()[..],
            all[all.len() - 3..all.len() - 1]
        );
    })
    .await;
}

async fn gw(d: &Dash, path: &str, body: Value) -> reqwest::Response {
    d.http.post(d.url(path)).json(&body).send().await.unwrap()
}

#[tokio::test]
async fn the_gateway_passes_bytes_and_marks_one_row() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true", "");
    d.project("two", "", "");
    let chat = |model: &str, text: &str, stream: bool| {
        json!({"model": model, "messages": [{"role": "user", "content": text}], "max_tokens": 40, "stream": stream,
            "cache_prompt": false, "ignore_eos": true})
    };
    assert_eq!(
        gw(&d, "/gw/nobody/v1/chat/completions", chat(A, "x", false))
            .await
            .status(),
        404
    );
    assert_eq!(
        gw(&d, "/gw/one/v1/chat/completions", chat(A, "x", false))
            .await
            .status(),
        409
    );
    d.leased("one", json!({})).await;
    assert_eq!(
        gw(&d, "/gw/two/v1/chat/completions", chat(A, "x", false))
            .await
            .status(),
        409
    );

    // The same through the gateway as straight to the server, but for ids and times.
    let words = |text: &str| -> Vec<String> {
        let data = text
            .lines()
            .filter_map(|l| l.strip_prefix("data: "))
            .filter_map(|l| serde_json::from_str::<Value>(l).ok());
        data.filter_map(|v| {
            v["choices"][0]["delta"]["content"]
                .as_str()
                .map(String::from)
        })
        .collect()
    };
    // The setup made one call, and its row can come a moment after the lease.
    d.until("the row of the test generation", 5, async || {
        d.calls().await.len() == 1
    })
    .await;
    let before = 1;
    let ours = gw(
        &d,
        "/gw/one/v1/chat/completions",
        chat("writer", "tell me a story", true),
    )
    .await;
    assert!(
        ours.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    assert!(
        ours.headers().contains_key("x-fake-task"),
        "headers of the server were lost"
    );
    let ours = ours.text().await.unwrap();
    let direct = d
        .http
        .post(d.router_url("/v1/chat/completions"))
        .json(&chat(A, "tell me a story", true))
        .send()
        .await;
    let direct = direct.unwrap().text().await.unwrap();
    assert!(words(&ours).len() > 10 && words(&ours) == words(&direct));
    assert_eq!(ours.contains("[DONE]"), direct.contains("[DONE]"));
    d.until("two rows, one marked", 8, async || {
        let calls = d.calls().await;
        let exact: Vec<&Value> = calls.iter().filter(|c| c["ttft_exact"] == true).collect();
        calls.len() == before + 2
            && exact.len() == 1
            && exact[0]["project"] == "one"
            && exact[0]["ttft_ms"].as_f64() > Some(0.0)
    })
    .await;
    // Errors come through as they are.
    let long: String = "word ".repeat(5000);
    let refused = gw(
        &d,
        "/gw/one/v1/chat/completions",
        chat("writer", &long, false),
    )
    .await;
    assert_eq!(refused.status(), 400);
    assert!(refused.text().await.unwrap().contains("exceed"));
    let models: Value = d
        .http
        .get(d.url("/gw/one/v1/models"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(models["data"].is_array());
}

#[tokio::test]
async fn leaving_the_gateway_cancels_and_a_dead_server_is_502() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true", "");
    let id = d.leased("one", json!({})).await;
    d.fake(json!({"gen_tps": 20}));
    let body = json!({"model": "writer", "prompt": "a b c", "max_tokens": 3000, "stream": true, "ignore_eos": true});
    let mut stream = gw(&d, "/gw/one/v1/completions", body.clone())
        .await
        .bytes_stream();
    stream.next().await.unwrap().unwrap();
    drop(stream);
    d.until("the call was cancelled", 5, async || {
        d.calls()
            .await
            .iter()
            .any(|c| c["status"] == "cancelled" && c["project"] == "one")
    })
    .await;
    d.until("the slot is free", 5, async || {
        d.model(A).await["stats"]["busy"] == 0
    })
    .await;
    let before = d.ledger().len();
    // Killed with the call under way: an error for the caller, and no second try.
    let mut stream = gw(&d, "/gw/one/v1/completions", body.clone())
        .await
        .bytes_stream();
    stream.next().await.unwrap().unwrap();
    kill(d.pid().await);
    let port = d.router;
    d.until("the port is closed", 5, async || !port_open(port))
        .await;
    let r = gw(&d, "/gw/one/v1/completions", body).await;
    assert!([502, 409].contains(&r.status().as_u16()), "{}", r.status());
    assert!(d.ledger().len() <= before + 1);
    d.lease_is(&id, "failed").await;
}

#[tokio::test]
async fn live_updates() {
    let d = Dash::new(json!({})).await;
    let r = d.http.get(d.url("/api/events")).send().await.unwrap();
    assert!(
        r.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let mut stream = r.bytes_stream();
    let mut text = String::new();
    let mut read = async |until: &str| {
        let find = async {
            while !text.contains(until) {
                text += &String::from_utf8_lossy(&stream.next().await.unwrap().unwrap());
            }
        };
        tokio::time::timeout(Duration::from_secs(5), find)
            .await
            .unwrap_or_else(|_| panic!("no {until} in time"));
        text.clone()
    };
    assert!(read("\n\n").await.contains("event: state"));
    d.act("/api/server/start", json!({})).await;
    read("\"phase\":\"running\"").await;
}

#[tokio::test]
async fn runs_reports_and_history() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true", "");
    let mut ids = vec![];
    for n in 0..2 {
        let id = d.leased("one", json!({"name": format!("take {n}")})).await;
        for i in 0..3u64 {
            d.generate(A, 20, 100 + i).await;
        }
        agree(&d, "before the release").await;
        d.act("/api/lease/release", json!({"id": id})).await;
        ids.push(d.lease(&id).await["run_id"].as_i64().unwrap());
    }
    let run = |id: i64| format!("/api/runs/{id}");
    d.until("closed", 5, async || {
        d.ok(&run(ids[1])).await["run"]["status"] == "finished"
    })
    .await;
    let r = d.ok(&run(ids[0])).await["run"].clone();
    assert_eq!(
        (&r["name"], &r["project"]),
        (&json!("take 0"), &json!("one"))
    );
    assert_eq!(r["summary"]["calls"], 4, "three calls and the test: {r}");
    let listed = d.ok("/api/runs?project=one&n=1").await["runs"].clone();
    assert_eq!(
        (listed.as_array().unwrap().len(), &listed[0]["id"]),
        (1, &json!(ids[1]))
    );
    let html = d
        .http
        .get(d.url(&format!("{}/report", run(ids[0]))))
        .send()
        .await
        .unwrap();
    assert!(
        html.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    assert!(html.text().await.unwrap().contains("take 0"));
    d.until("the report is on disk", 5, async || {
        let files = std::fs::read_dir(d.path("logs/runs"))
            .into_iter()
            .flatten()
            .flatten();
        files
            .filter(|f| f.path().extension().is_some_and(|e| e == "html"))
            .count()
            == 2
    })
    .await;
    let c = d
        .ok(&format!("/api/runs/compare?a={}&b={}", ids[0], ids[1]))
        .await;
    assert!(!c["rows"].as_array().unwrap().is_empty(), "{c}");
    assert_eq!(d.get("/api/runs/999").await.0, 404);
    assert_eq!(d.get("/api/runs/odd").await.0, 404);
    assert_eq!(d.get("/api/runs/compare?a=1").await.0, 400);
    let h = d.ok("/api/history?metric=calls&points=10").await;
    assert_eq!(
        h["points"].as_array().map(Vec::len).unwrap_or(10),
        10,
        "{h}"
    );
    assert_eq!(d.get("/api/history?metric=odd").await.0, 400);
    let reuse = d.ok("/api/reuse?project=one&days=7").await;
    let by: HashMap<&str, &Value> = reuse["models"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (m["model"].as_str().unwrap(), m))
        .collect();
    assert!(
        by[A]["reuse_pct"].is_number() && by[A]["calls"].as_u64() >= Some(6),
        "{reuse}"
    );
}

/// The run's sums are the ledger's, less the calls that broke off, and the run says how many those are.
#[tokio::test]
async fn a_run_adds_up_to_the_ledger() {
    both_builds(async |build| {
        let d = Dash::new(json!({})).await;
        d.project("one", "allow_unattended = true\nauto_restart = true", "");
        d.fake(json!({"build": build, "gen_tps": 60}));
        let id = d.leased("one", json!({})).await;
        for n in 3..8 {
            d.generate(A, 6, n).await;
        }
        // One client leaves in the middle of its answer.
        let _ = tokio::time::timeout(Duration::from_millis(300), d.generate(A, 10, 2000)).await;
        d.until("the ledger has it", 5, async || {
            d.ledger().iter().any(|c| c["status"] == "cancelled")
        })
        .await;
        // And one call dies with the server.
        let pid = d.pid().await;
        tokio::join!(
            async { tokio::time::timeout(Duration::from_secs(1), d.http.post(d.router_url("/completion"))
                .json(&json!({"model": A, "prompt": "a b c", "n_predict": 2000, "ignore_eos": true})).send()).await.ok() },
            async {
                tokio::time::sleep(Duration::from_millis(400)).await;
                kill(pid);
            }
        );
        d.state_where("it runs again", 25, |s| {
            s["server"]["pid"].as_u64().is_some_and(|p| p != pid) && s["lease"]["holder"]["status"] == "active"
                && s["run"]["summary"]["restarts"] == 1 && s["server"]["step"] == ""
        })
        .await;
        d.generate(A, 6, 9).await;
        d.act("/api/lease/release", json!({"id": id})).await;
        let run = d.lease(&id).await["run_id"].clone();
        let whole: Vec<Value> = d.ledger().into_iter().filter(|c| c["status"] == "ok").collect();
        let sum = |k: &str| whole.iter().map(|c| c[k].as_u64().unwrap()).sum::<u64>();
        d.until("the run adds up", 5, async || {
            let s = d.ok(&format!("/api/runs/{run}")).await["run"]["summary"].clone();
            s["unknown_tokens"] == 2
                && s["cancelled"].as_u64().unwrap() + s["errors"].as_u64().unwrap() == 2
                && s["calls"] == whole.len() + 2
                && ["prompt", "reused", "out"].iter().all(|k| s[format!("{k}_tokens")] == sum(k))
        })
        .await;
        let page = d.http.get(d.url(&format!("/api/runs/{run}/report"))).send().await.unwrap();
        let page = page.text().await.unwrap();
        assert!(page.contains("not known for 2 calls"));
    })
    .await;
}

/// One call has one end time, read live or later, so calls keep their order whenever the dashboard was away.
#[tokio::test]
async fn end_times_do_not_depend_on_when_the_log_is_read() {
    both_builds(async |build| {
        let mut d = Dash::folder(json!({}));
        d.fake(json!({"build": build, "gen_tps": 600}));
        d.launch().await;
        d.act("/api/server/start", json!({})).await;
        d.load(A).await;
        let times = async |d: &Dash| -> Vec<(i64, f64)> {
            let n = d.ledger().len();
            d.until("all rows", 5, async || d.calls().await.len() == n)
                .await;
            let row = |c: &Value| (c["task"].as_i64().unwrap(), c["ts"].as_f64().unwrap());
            d.calls().await.iter().map(row).collect()
        };
        for _ in 0..3 {
            d.generate(A, 5, 20).await;
        }
        let live = times(&d).await;
        d.kill_dashboard();
        for _ in 0..6 {
            d.generate(A, 5, 20).await;
        }
        d.launch().await;
        for _ in 0..3 {
            d.generate(A, 5, 20).await;
        }
        let all = times(&d).await;
        assert_eq!(all[..3], live[..]);
        assert!(all.is_sorted_by(|a, b| a.0 < b.0 && a.1 < b.1), "{all:?}");
        // The server's own word on it.
        for c in d.ledger() {
            let row = all
                .iter()
                .find(|r| Some(r.0) == c["task"].as_i64())
                .unwrap();
            let off = (row.1 - c["ended"].as_f64().unwrap()).abs();
            assert!(off < 0.4, "{build}: {off} s off");
        }
        // Without its history the dashboard reads the whole log again.
        d.kill_dashboard();
        for f in ["dash.db", "dash.db-wal", "dash.db-shm"] {
            let _ = std::fs::remove_file(d.path(f));
        }
        d.launch().await;
        assert_eq!(times(&d).await, all);
    })
    .await;
}

/// One request with its path exactly as given; a normal client would tidy it up first. Returns the status.
async fn raw(d: &Dash, path: &str, body: Value) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut c = tokio::net::TcpStream::connect(("127.0.0.1", d.port))
        .await
        .unwrap();
    let body = body.to_string();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        d.port,
        body.len()
    );
    c.write_all((head + &body).as_bytes()).await.unwrap();
    let mut answer = String::new();
    c.read_to_string(&mut answer).await.unwrap();
    answer.split(' ').nth(1).unwrap().parse().unwrap()
}

#[tokio::test]
async fn the_gateway_passes_nothing_but_v1() {
    let d = Dash::new(json!({})).await;
    d.project("one", "allow_unattended = true", "");
    d.leased("one", json!({})).await;
    let model = json!({"model": A});
    for path in [
        "v1/../models/unload",
        "v1/%2e%2e/models/unload",
        "v1/%2E./models/unload",
        "v1/x/../../models/unload",
        "v1/..%2fmodels/unload",
        "v1/..%5cmodels%5cunload",
        "v1/%252e%252e/models/unload",
        "v1/..\\models\\unload",
        "v1/./models/unload",
        "models/unload",
        "%76%31/../models/unload",
    ] {
        assert_eq!(
            raw(&d, &format!("/gw/one/{path}"), model.clone()).await,
            404,
            "{path}"
        );
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(d.model(A).await["status"], "loaded");
    // What is allowed stays as it is, also with a query.
    let ask = json!({"model": "writer", "prompt": "a", "max_tokens": 3});
    for path in ["v1/completions", "v1/completions?a=../b"] {
        assert_eq!(
            raw(&d, &format!("/gw/one/{path}"), ask.clone()).await,
            200,
            "{path}"
        );
    }
}

#[tokio::test]
async fn a_row_that_cannot_be_stored_does_not_stop_the_reader() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    d.generate(A, 5, 20).await;
    d.until("the first row", 5, async || d.calls().await.len() == 1)
        .await;
    d.sql("CREATE TRIGGER no BEFORE INSERT ON calls WHEN new.out_tokens = 13 BEGIN SELECT raise(ABORT, 'not this one'); END");
    for n in [13, 21, 13, 22] {
        d.generate(A, 5, n).await;
    }
    d.until("the good rows", 5, async || {
        let calls = d.calls().await;
        let out: Vec<&Value> = calls.iter().map(|c| &c["out_tokens"]).collect();
        out == [20, 21, 22]
    })
    .await;
    let log = d.read("logs/launcher.log");
    assert_eq!(log.matches("not this one").count(), 2, "{log}");
}
