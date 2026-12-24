mod common;
use common::{EXE, Fake, free_port, temp_dir, words};
use futures_util::StreamExt;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

#[tokio::test]
async fn a_call_is_answered_logged_and_in_the_ledger() {
    let fake = Fake::router(json!({})).await;
    assert_eq!(fake.status("a").await["value"], "unloaded");
    let body = json!({"model": "a", "prompt": words(20), "n_predict": 5, "n_probs": 3});
    let response = fake
        .http
        .post(fake.url("/completion"))
        .json(&body)
        .send()
        .await
        .unwrap();
    let task: i64 = response.headers()["x-fake-task"]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    let first: Value = response.json().await.unwrap();
    assert_eq!(first["tokens_predicted"], 5);
    assert_eq!(first["timings"]["prompt_n"], 20);
    assert_eq!(
        first["completion_probabilities"][4]["top_logprobs"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    let (_, second) = fake.post("/completion", body).await;
    assert_eq!(second["content"], first["content"]);
    assert_eq!(second["timings"]["cache_n"], 19);
    assert_eq!(second["timings"]["prompt_n"], 1);

    let ledger = fake.ledger().await;
    assert_eq!(ledger.len(), 2);
    assert_eq!(ledger[0]["task"], task);
    assert_eq!(ledger[0]["status"], "ok");
    assert_eq!(
        (
            &ledger[1]["prompt"],
            &ledger[1]["reused"],
            &ledger[1]["out"]
        ),
        (&json!(1), &json!(19), &json!(5))
    );
    let file = std::fs::read_to_string(fake.dir.join("ledger")).unwrap();
    assert_eq!(file.lines().count(), 2);

    let log = fake.log();
    assert!(
        log.contains(&format!(
            "task {task} | stop processing: n_tokens = 24, truncated = 0"
        )),
        "{log}"
    );
    assert!(log.contains("spawning server instance with name=a on port"));
}

#[tokio::test]
async fn too_long_is_rejected_and_a_full_context_truncates() {
    let fake = Fake::router(json!({"gen_tps": 5000})).await;
    let (status, body) = fake
        .post("/completion", json!({"model": "a", "prompt": words(600)}))
        .await;
    assert_eq!(status, 400);
    assert_eq!(body["error"]["n_prompt_tokens"], 600);
    assert_eq!(body["error"]["n_ctx"], 512);
    let (status, body) = fake
        .post(
            "/completion",
            json!({"model": "a", "prompt": words(500), "n_predict": 100}),
        )
        .await;
    assert_eq!(
        (status, &body["truncated"], &body["tokens_predicted"]),
        (200, &json!(true), &json!(12))
    );
    // The router passes its child's lines on a moment after the answer.
    fake.until("the log has the end of the call", async || {
        fake.log().contains("n_tokens = 511, truncated = 1")
    })
    .await;
    let states: Vec<Value> = fake
        .ledger()
        .await
        .iter()
        .map(|e| e["status"].clone())
        .collect();
    assert_eq!(states, ["rejected", "truncated"]);
}

#[tokio::test]
async fn a_client_that_leaves_ends_the_work() {
    let fake = Fake::router(json!({"gen_tps": 20})).await;
    fake.load("a").await;
    let body = json!({"model": "a", "prompt": "one two", "n_predict": 400, "stream": true});
    let response = fake.http.post(fake.url("/v1/chat/completions"))
        .json(&json!({"model": "a", "messages": [{"role": "user", "content": "one two"}], "max_tokens": 400, "stream": true}))
        .send().await.unwrap();
    let mut pieces = response.bytes_stream();
    pieces.next().await.unwrap().unwrap();
    pieces.next().await.unwrap().unwrap();
    // Two more fill the slots, and a third waits.
    let sent: Vec<_> = (0..2)
        .map(|_| {
            tokio::spawn(
                fake.http
                    .post(fake.url("/completion"))
                    .json(&body)
                    .timeout(Duration::from_millis(1500))
                    .send(),
            )
        })
        .collect();
    drop(pieces);
    for s in sent {
        drop(s.await.unwrap());
    }
    fake.until("three cancelled calls", async || {
        fake.ledger().await.len() == 3
    })
    .await;
    assert!(
        fake.ledger()
            .await
            .iter()
            .all(|e| e["status"] == "cancelled")
    );
    let (_, slots) = fake.get("/slots?model=a&autoload=false").await;
    assert!(
        slots
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["is_processing"] == false)
    );
    fake.until("three lines about it", async || {
        fake.log().matches("cancel task, id_task").count() == 3
    })
    .await;
}

#[tokio::test]
async fn a_queue_forms_and_shows_in_metrics() {
    let fake = Fake::router(json!({"build": "b13681", "gen_tps": 30})).await;
    fake.load("a").await;
    // One after another: calls sent at the same moment may join the queue in any order.
    let mut calls = vec![];
    for i in 0..4 {
        let body = json!({"model": "a", "prompt": format!("{i} x"), "n_predict": 30});
        calls.push(tokio::spawn(
            fake.http.post(fake.url("/completion")).json(&body).send(),
        ));
        let (busy, waiting) = (2.min(i + 1), (i - 1).max(0));
        fake.until("the call has its place", async || {
            let (_, text) = fake.get("/metrics?model=a").await;
            let text = text.as_str().unwrap();
            text.contains(&format!("llamacpp:requests_processing {busy}\n"))
                && text.contains(&format!("llamacpp:requests_deferred {waiting}\n"))
        })
        .await;
    }
    for call in calls {
        assert_eq!(call.await.unwrap().unwrap().status(), 200);
    }
    // The queue is first come, first served, so starts and ends keep the order of the tasks.
    let ledger = fake.ledger().await;
    assert!(ledger[0]["task"].as_i64() < ledger[3]["task"].as_i64());
    assert!(ledger.iter().all(|e| e["status"] == "ok"));
}

#[tokio::test]
async fn slots_block_while_reading_in_the_old_build_only() {
    for (build, blocks) in [("b9524", true), ("b13681", false)] {
        let fake = Fake::router(json!({"build": build, "prompt_tps": 300})).await;
        fake.load("a").await;
        let body = json!({"model": "a", "prompt": words(450), "n_predict": 1});
        let call = tokio::spawn(fake.http.post(fake.url("/completion")).json(&body).send());
        tokio::time::sleep(Duration::from_millis(300)).await;
        let start = Instant::now();
        let (status, slots) = fake.get("/slots?model=a&autoload=false").await;
        assert_eq!(status, 200);
        assert_eq!(
            start.elapsed() > Duration::from_millis(600),
            blocks,
            "{build}"
        );
        if !blocks {
            let busy = slots
                .as_array()
                .unwrap()
                .iter()
                .find(|s| s["is_processing"] == true)
                .unwrap();
            assert_eq!(busy["n_prompt_tokens"], 450);
            assert_eq!(busy["next_token"][0]["n_decoded"], 0);
        }
        call.await.unwrap().unwrap();
    }
}

#[tokio::test]
async fn the_ways_loading_fails() {
    let config = json!({"load_ms": 50, "fail_load": ["a"], "die_load": ["b"]});
    let fake = Fake::router(config).await;
    for id in ["a", "b"] {
        assert_eq!(fake.post("/models/load", json!({"model": id})).await.0, 200);
    }
    fake.until("a failed", async || {
        fake.status("a").await["failed"] == true
    })
    .await;
    assert_eq!(fake.status("a").await["exit_code"], 1);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(fake.status("b").await["value"], "loading");
    let (status, _) = fake.get("/slots?model=b&autoload=false").await;
    assert_eq!(status, 500);
    assert_eq!(
        fake.post("/models/unload", json!({"model": "b"})).await.0,
        200
    );
    fake.until("b is out", async || {
        fake.status("b").await["value"] == "unloaded"
    })
    .await;

    fake.config(json!({"load_ms": 50, "hang_load": ["a"]}));
    assert_eq!(
        fake.post("/models/load", json!({"model": "a"})).await.0,
        200
    );
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(fake.status("a").await["value"], "loading");
    assert_eq!(fake.get("/slots?model=a&autoload=false").await.0, 503);
    assert_eq!(
        fake.post("/models/unload", json!({"model": "a"})).await.0,
        200
    );
    fake.until("a is out", async || {
        fake.status("a").await["value"] == "unloaded"
    })
    .await;
}

#[tokio::test]
async fn errors_have_the_real_words() {
    let fake = Fake::router(json!({"no_output": ["a"]})).await;
    let message = |v: &Value| {
        v["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };
    let (status, body) = fake.post("/models/load", json!({"model": "zzz"})).await;
    assert_eq!((status, message(&body).as_str()), (404, "File Not Found"));
    let (status, body) = fake.post("/models/unload", json!({"model": "a"})).await;
    assert_eq!(
        (status, message(&body).as_str()),
        (400, "model is not running")
    );
    let (status, body) = fake.get("/slots?model=a&autoload=false").await;
    assert_eq!(
        (status, message(&body).as_str()),
        (400, "model is not loaded")
    );
    let (status, body) = fake
        .post("/completion", json!({"model": "a", "prompt": "x"}))
        .await;
    assert_eq!((status, message(&body).as_str()), (500, "Compute error."));
    let (status, body) = fake.post("/models/load", json!({"model": "a"})).await;
    assert_eq!(
        (status, message(&body).as_str()),
        (400, "model is already running")
    );
    let (status, _) = fake.post("/completion", json!({"model": "a"})).await;
    assert_eq!(status, 400);
    assert_eq!(fake.ledger().await[0]["status"], "error");
}

#[tokio::test]
async fn a_killed_model_leaves_an_error_in_the_ledger() {
    let fake = Fake::router(json!({"gen_tps": 5})).await;
    let body = json!({"model": "a", "prompt": "x", "n_predict": 400});
    let call = tokio::spawn(fake.http.post(fake.url("/completion")).json(&body).send());
    fake.until("a slot is busy", async || {
        fake.get("/slots?model=a&autoload=false").await.1[0]["is_processing"] == true
            || fake.get("/slots?model=a&autoload=false").await.1[1]["is_processing"] == true
    })
    .await;
    fake.post("/models/unload", json!({"model": "a"})).await;
    assert_eq!(call.await.unwrap().unwrap().status(), 500);
    fake.until("the call is noted", async || fake.ledger().await.len() == 1)
        .await;
    assert_eq!(fake.ledger().await[0]["status"], "error");
}

#[tokio::test]
async fn the_limit_unloads_the_oldest_and_a_changed_preset_reloads() {
    let fake = Fake::router_with(json!({"load_ms": 20}), &["--models-max", "1"]).await;
    fake.load("a").await;
    fake.load("b").await;
    assert_eq!(fake.status("a").await["value"], "unloaded");
    let ini = std::fs::read_to_string(fake.dir.join("models.ini")).unwrap();
    std::fs::write(fake.dir.join("models.ini"), ini.replace("8192", "4096")).unwrap();
    fake.get("/models?reload=1").await;
    let status = fake.status("b").await;
    assert_eq!(status["value"], "unloaded");
    let args: Vec<&str> = status["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let at = args.iter().position(|a| *a == "--ctx-size").unwrap();
    assert_eq!(args[at + 1], "4096");
}

#[tokio::test]
async fn it_crashes_after_the_asked_number_of_calls() {
    let mut fake = Fake::router(json!({"crash_after_calls": 2})).await;
    for _ in 0..2 {
        let (status, _) = fake
            .post("/completion", json!({"model": "a", "prompt": "x"}))
            .await;
        assert_eq!(status, 200);
    }
    let ended = tokio::time::timeout(Duration::from_secs(5), fake.child.wait()).await;
    assert!(!ended.unwrap().unwrap().success());
    // Its model process sees that the router is gone.
    fake.until("the child stops too", async || {
        fake.log().contains("EOF on stdin")
    })
    .await;
}

#[tokio::test]
async fn a_batch_and_copies_are_tasks_of_their_own() {
    let fake = Fake::router(json!({})).await;
    let (_, both) = fake
        .post(
            "/completion",
            json!({"model": "a", "prompt": ["one two", "three"], "n_predict": 2}),
        )
        .await;
    assert_eq!(both.as_array().unwrap().len(), 2);
    let (_, copies) = fake
        .post(
            "/v1/completions",
            json!({"model": "a", "prompt": "four", "n": 2, "max_tokens": 2}),
        )
        .await;
    assert_eq!(copies["choices"].as_array().unwrap().len(), 2);
    assert_eq!(fake.ledger().await.len(), 4);
    fake.until("the line about the child call", async || {
        fake.log().matches("is_child = 1").count() == 1
    })
    .await;
}

#[tokio::test]
async fn a_single_model_without_a_router() {
    let dir = temp_dir();
    let model = dir.join("one.gguf");
    std::fs::write(&model, b"").unwrap();
    let model = model.display().to_string();
    let fake = Fake::start(dir, json!({}), &["-m", &model, "-c", "256", "-np", "1"]).await;
    let (_, list) = fake.get("/v1/models").await;
    assert_eq!(list["data"][0]["id"], "one.gguf");
    let (_, props) = fake.get("/props").await;
    assert_eq!(props["default_generation_settings"]["n_ctx"], 256);
    let (status, _) = fake.post("/completion", json!({"prompt": "x"})).await;
    assert_eq!(status, 200);
    assert_eq!(fake.ledger().await.len(), 1);
    assert_eq!(fake.get("/metrics").await.0, 501);
}

#[tokio::test]
async fn the_estimate_and_a_taken_port() {
    let dir = temp_dir();
    let file = dir.join("big.gguf");
    std::fs::File::create(&file)
        .unwrap()
        .set_len(300 << 20)
        .unwrap();
    let out = std::process::Command::new(EXE)
        .args(["-fitp", "on", "-ngl", "99", "-c", "3200", "-m"])
        .arg(&file)
        .output()
        .unwrap();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "CUDA0 300 100 100 \nHost 0 0 0 \n"
    );
    std::fs::remove_dir_all(&dir).unwrap();

    let port = free_port();
    let _taken = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let out = std::process::Command::new(EXE)
        .args(["--port", &port.to_string()])
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stdout).contains("couldn't bind HTTP server socket"));
}
