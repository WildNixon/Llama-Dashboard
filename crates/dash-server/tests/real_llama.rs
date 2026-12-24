//! The same promises on a real llama-server. Needs one, so it runs only when asked for:
//! `LLAMA_SERVER=/path/llama-server LLAMA_MODELS=/folder/with/two/gguf cargo test --test real_llama -- --ignored`
mod common;
use common::*;
use futures_util::{StreamExt, future::join_all};
use serde_json::{Value, json};
use std::{path::PathBuf, time::Duration, time::Instant};

fn real() -> (Dash, String, String) {
    let var = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("set {k}")));
    let (exe, models) = (var("LLAMA_SERVER"), var("LLAMA_MODELS"));
    let d = Dash::folder(json!({
        "server_exe": exe, "models_dir": models, "extra_args": ["--threads", "2", "--no-warmup"], "default_ctx": 1024
    }));
    std::fs::remove_file(d.path("models.ini")).unwrap();
    let mut ids: Vec<String> = std::fs::read_dir(models)
        .unwrap()
        .flatten()
        .map(|f| f.path())
        .filter(|p| p.extension().is_some_and(|e| e == "gguf"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let (a, b) = (ids[0].clone(), ids[1].clone());
    d.write("projects/one.toml", &format!(
        "name = \"one\"\nallow_unattended = true\nauto_restart = true\n[profile.p]\nmodels = [\n  {{ role = \"writer\", id = \"{a}\", ctx = 1024, slots = 2 }},\n  {{ role = \"grader\", id = \"{b}\", ctx = 512, slots = 1 }},\n]\n"
    ));
    (d, a, b)
}

#[tokio::test]
#[ignore = "needs a real llama-server"]
async fn a_night_on_a_real_server() {
    let (mut d, a, b) = real();
    d.launch().await;
    let id = d.leased("one", json!({})).await;
    let s = d.state().await;
    assert_eq!(s["notices"], json!([]), "{s}");
    let ready = d.ok("/api/profile/ready").await;
    assert_eq!(ready["ready"], true, "{ready}");
    assert_eq!(
        (d.slots(&a).await, d.slots(&b).await),
        (vec![1024, 1024], vec![512])
    );
    let tests = d.calls().await.len();
    assert_eq!(tests, 2, "one test generation each");

    // Counted here: what came back is the truth.
    let sent =
        join_all((0..9u64).map(|i| d.generate(if i % 3 == 0 { &b } else { &a }, 4, 10 + i))).await;
    // b9524 answers 500 after the work when it cannot make sense of a random model's text. Such a call has a row too.
    let truth = sent
        .iter()
        .filter(|(status, _)| *status == 200)
        .map(|(_, v)| v["tokens_predicted"].as_u64().unwrap());
    let truth: Vec<u64> = truth.collect();
    d.until(
        "nine rows, with the counts the server told",
        10,
        async || {
            let calls = d.calls().await;
            let mut outs: Vec<u64> = calls[tests..]
                .iter()
                .map(|c| c["out_tokens"].as_u64().unwrap())
                .collect();
            let all = truth.iter().all(|n| {
                outs.iter()
                    .position(|o| o == n)
                    .map(|i| outs.swap_remove(i))
                    .is_some()
            });
            all && calls.len() == tests + 9
        },
    )
    .await;

    let (status, _) = d.generate(&b, 2000, 5).await;
    assert_eq!(status, 400);
    d.until("the refusal is a row", 3, async || {
        d.calls()
            .await
            .iter()
            .any(|c| c["status"] == "rejected" && c["model"] == b.as_str())
    })
    .await;

    // Always the most likely word: b9524 breaks a stream off by itself when a random model's text is not valid.
    let body = json!({"model": "writer", "temperature": 0, "messages": [{"role": "user", "content": "hello"}], "max_tokens": 25, "stream": true});
    let r = d
        .http
        .post(d.url("/gw/one/v1/chat/completions"))
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let text = r.text().await.unwrap();
    assert!(text.contains("[DONE]"), "{text}");
    d.until("the gateway's row", 8, async || {
        d.calls()
            .await
            .iter()
            .any(|c| c["ttft_exact"] == true && c["project"] == "one")
    })
    .await;

    let n = d.calls().await.len();
    let body = json!({"model": "writer", "prompt": "once", "max_tokens": 900, "temperature": 0, "stream": true, "ignore_eos": true});
    let mut stream = d
        .http
        .post(d.url("/gw/one/v1/completions"))
        .json(&body)
        .send()
        .await
        .unwrap()
        .bytes_stream();
    stream.next().await.unwrap().unwrap();
    d.until("shown as busy", 5, async || {
        d.model(&a).await["stats"]["busy"] == 1
    })
    .await;
    let m = d
        .state_where("what the call in the slot asks for", 5, |s| {
            let m = find(&s["models"], "id", &a);
            let slots = m["stats"]["slots"].as_array().cloned();
            slots
                .unwrap_or_default()
                .iter()
                .any(|s| s["phase"] == "writing" && s["params"]["n_predict"] == 900)
        })
        .await;
    let m = find(&m["models"], "id", &a);
    assert!(m["stats"]["ctx_peak"].as_u64() > Some(20), "{m}");
    assert!(m["stats"]["busy_per_decode"].as_f64() >= Some(1.0), "{m}");
    // Only a router started with --models-memory-margin measures it.
    assert!(m["memory"].is_null(), "{m}");
    drop(stream);
    d.until("cancelled, in one row", 10, async || {
        let calls = d.calls().await;
        calls.len() == n + 1 && calls[n]["status"] == "cancelled"
    })
    .await;

    let p = d
        .act(
            "/api/probe",
            json!({"model": a, "prompt": "one", "n_predict": 4, "top": 5}),
        )
        .await;
    assert_eq!(p["tokens"].as_array().unwrap().len(), 4, "{p}");
    let f = d.act("/api/fit", json!({"profile": "one/p"})).await;
    assert!(f["models"][0]["total_mib"].as_f64() > Some(1.0), "{f}");

    // While closed, then a crash, then Stop.
    let n = n + 2;
    d.until("the probe is a row", 5, async || d.calls().await.len() == n)
        .await;
    d.kill_dashboard();
    d.generate(&a, 6, 31).await;
    d.launch().await;
    d.until("the call made while closed, once", 5, async || {
        let calls = d.calls().await;
        calls.len() == n + 1 && calls[n]["out_tokens"] == 31
    })
    .await;
    assert_eq!(d.lease(&id).await["status"], "active");
    let pid = d.pid().await;
    kill(pid);
    d.state_where("restarted", 40, |s: &Value| {
        s["server"]["pid"] != pid
            && s["lease"]["holder"]["message"]
                .to_string()
                .contains("Restarted")
    })
    .await;
    let begun = Instant::now();
    d.act("/api/server/stop", json!({"confirm": true})).await;
    assert!(begun.elapsed() < Duration::from_secs(5) && !port_open(d.router));
}

#[tokio::test]
#[ignore = "needs a real llama-server"]
async fn settings_and_a_speed_test_on_a_real_server() {
    let (mut d, a, b) = real();
    d.launch().await;
    d.act("/api/profile/apply", json!({"name": "one/p"})).await;
    let r = d
        .act(
            "/api/models/settings",
            json!({"model": b, "ctx": 768, "slots": 1}),
        )
        .await;
    assert_eq!(
        (&r["reloaded"], d.slots(&b).await),
        (&json!([b]), vec![768]),
        "{r}"
    );
    let r = d.act("/api/profile/apply", json!({"name": "one/p"})).await;
    assert_eq!(r["restarted"], false);
    let tests = json!([{"setting": "ctx", "value": "512"}, {"setting": "slots", "value": "1"}]);
    d.act(
        "/api/bench/start",
        json!({"project": "one", "profile": "p", "model": a, "n_predict": 20, "repeats": 1,
        "prompt": "a b", "tests": tests, "confirm": true}),
    )
    .await;
    d.until("the speed test is done", 90, async || {
        d.ok("/api/bench").await["bench"]["status"] == "done"
    })
    .await;
    let v = d.ok("/api/bench").await["bench"].clone();
    assert!(
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["error"].is_null() && r["tps"].as_f64() > Some(0.0)),
        "{v}"
    );
    assert_eq!(
        (d.slots(&a).await, d.slots(&b).await),
        (vec![1024, 1024], vec![768])
    );
}
