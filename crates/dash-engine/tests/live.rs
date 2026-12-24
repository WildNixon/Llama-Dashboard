//! The reader against running servers: every request the fake server's ledger knows must come out of the log once, with the
//! same numbers. A real build has no ledger, so there the client's answers are compared.
mod common;
#[path = "common/server.rs"]
mod server;
use common::{folder, real};
use dash_engine::log::{LogCall, LogEvent, LogParser};
use dash_types::CallStatus;
use serde_json::{Value, json};
use server::{Server, until};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn unix_now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs_f64()
}

fn calls(log: &[u8]) -> Vec<LogCall> {
    let mut parser = LogParser::new(0);
    let events = parser.push(log);
    assert!(parser.format_known());
    let calls = events.into_iter().filter_map(|e| match e {
        LogEvent::Call(c) => Some(c),
        _ => None,
    });
    calls.collect()
}

struct Asker {
    http: reqwest::Client,
    base: String,
}

impl Asker {
    fn new(server: &Server) -> Self {
        let http = reqwest::Client::builder().no_proxy().build().unwrap();
        Asker {
            http,
            base: server.client.base.clone(),
        }
    }

    fn ask(&self, body: Value) -> tokio::task::JoinHandle<(u16, Value)> {
        let request = self
            .http
            .post(format!("{}/completion", self.base))
            .json(&body);
        tokio::spawn(async move {
            let response = request.send().await.unwrap();
            (
                response.status().as_u16(),
                response.json().await.unwrap_or_default(),
            )
        })
    }

    /// Goes away after `after`.
    fn cut(&self, body: Value, after: Duration) -> tokio::task::JoinHandle<()> {
        let request = self
            .http
            .post(format!("{}/completion", self.base))
            .json(&body);
        tokio::spawn(async move {
            let whole = async { request.send().await.unwrap().bytes().await.map(drop) };
            assert!(
                tokio::time::timeout(after, whole).await.is_err(),
                "it should not have been done yet"
            );
        })
    }
}

fn words(from: usize, n: usize) -> String {
    (from..from + n).map(|i| format!("w{i} ")).collect()
}

async fn against_the_ledger(build: &str) {
    let config =
        |more: &str| format!(r#"{{"build": "{build}", "load_ms": 50, "gen_tps": 300{more}}}"#);
    let drafting = config(r#", "draft_accept": 0.6"#);
    let started = unix_now();
    let server = Server::start(&config("")).await;
    let asker = Asker::new(&server);
    server.loaded("a").await;
    let body =
        |from, n, out: i64| json!({"model": "a", "prompt": words(from, n), "n_predict": out});

    // Six at once on two slots, some with a common start.
    let some: Vec<_> = (0..6)
        .map(|i| asker.ask(body(i / 2 * 50, 30 + i, 5 + i as i64)))
        .collect();
    for one in some {
        assert_eq!(one.await.unwrap().0, 200);
    }
    std::fs::write(server.dir.join("config.json"), &drafting).unwrap();
    assert_eq!(asker.ask(body(0, 600, 5)).await.unwrap().0, 400);
    assert_eq!(
        asker.ask(body(0, 500, 50)).await.unwrap().1["truncated"],
        true
    );
    let batch =
        json!({"model": "a", "prompt": ["one two", "three four five"], "n_predict": 3, "n": 2});
    assert_eq!(asker.ask(batch).await.unwrap().0, 200);

    // Two that write and one that waits, and all three clients go away.
    let short = Duration::from_millis(500);
    let cut: Vec<_> = (0..3)
        .map(|i| asker.cut(body(900 + i * 10, 5, 400), short))
        .collect();
    for one in cut {
        one.await.unwrap();
    }
    until("they have ended", async || ledger(&server).len() == 15).await;

    // Unloaded at work; the next process starts its tasks from 0 again.
    let lost = asker.ask(body(0, 5, 400));
    until("it runs", async || {
        let slots = server
            .client
            .slots(Some("a"), Duration::from_secs(1))
            .await
            .unwrap();
        slots.iter().any(|s| s.busy && s.decoded > 0)
    })
    .await;
    server.client.unload("a").await.unwrap();
    assert_eq!(lost.await.unwrap().0, 500);
    until("it is out", async || {
        server.status("a").await.status == "unloaded"
    })
    .await;
    std::fs::write(
        server.dir.join("config.json"),
        config(r#", "no_output": ["b"]"#),
    )
    .unwrap();
    assert_eq!(asker.ask(body(0, 5, 5)).await.unwrap().0, 200);
    let broken = json!({"model": "b", "prompt": "x y z"});
    assert_eq!(asker.ask(broken).await.unwrap().0, 500);

    let ledger = ledger(&server);
    // The router passes its child's lines on a moment after the answer.
    settled(async || calls(&server.log()).len() >= ledger.len()).await;
    let calls = calls(&server.log());
    assert!(calls.iter().filter(|c| c.draft_accepted > Some(0)).count() >= 3);
    assert_eq!(
        calls.len(),
        ledger.len(),
        "{}",
        String::from_utf8_lossy(&server.log())
    );
    for entry in &ledger {
        let same = |c: &&LogCall| {
            entry["model"] == c.model && entry["port"] == c.port.unwrap() && entry["task"] == c.task
        };
        let found: Vec<&LogCall> = calls.iter().filter(same).collect();
        assert_eq!(found.len(), 1, "{entry}");
        let call = found[0];
        let status = serde_json::to_value(call.status).unwrap();
        assert_eq!(entry["status"], status, "{entry} {call:?}");
        if matches!(call.status, CallStatus::Ok | CallStatus::Truncated) {
            assert_eq!(entry["prompt"], call.prompt_tokens, "{entry} {call:?}");
            assert_eq!(entry["reused"], call.reused_tokens, "{entry} {call:?}");
            assert_eq!(entry["out"], call.out_tokens, "{entry} {call:?}");
        }
        assert_eq!(
            entry["draft"].as_u64(),
            call.draft_tokens,
            "{entry} {call:?}"
        );
        assert_eq!(
            entry["draft_accepted"].as_u64(),
            call.draft_accepted,
            "{entry} {call:?}"
        );
        // The start line has a made-up date; the log's own clocks must still add up.
        let since_start = call.ended.unwrap() - log_start(&server.log());
        let late = entry["ended"].as_f64().unwrap() - started - since_start;
        assert!(late.abs() < 1.5, "{late} s between ledger and log: {entry}");
    }
}

#[tokio::test]
async fn the_older_build() {
    against_the_ledger("b9524").await;
}

#[tokio::test]
async fn the_newer_build() {
    against_the_ledger("b13681").await;
}

/// More tokens than the shared context holds: b13681 pauses calls and goes on with them later.
#[tokio::test]
#[ignore = "needs REAL_LLAMA_SERVER and REAL_MODEL"]
async fn a_real_build() {
    let (exe, model) = real().expect("set REAL_LLAMA_SERVER and REAL_MODEL");
    let server = Server::run(folder(), &exe, &model, "{}").await;
    let asker = Asker::new(&server);
    server.loaded("b").await;
    server.loaded("a").await;
    let body = |model: &str, text: &str, n: usize, out: u64| json!({"model": model, "prompt": text.repeat(n), "n_predict": out, "ignore_eos": true, "temperature": 0});
    let mut asked = Vec::new();
    for (i, text) in ["one ", "two ", "red ", "sun "].into_iter().enumerate() {
        asked.push(asker.ask(body("b", text, 200, 150)));
        asked.push(asker.ask(body("a", text, 10 + i, 10 + i as u64)));
    }
    asked.push(asker.ask(body("a", "word ", 900, 5)));
    asked.push(asker.ask(body("a", "one ", 10, 10)));
    let mut answers = Vec::new();
    for one in asked {
        answers.push(one.await.unwrap());
    }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let log = server.log();
    if let Ok(path) = std::env::var("KEEP_LOG") {
        std::fs::write(path, &log).unwrap();
    }
    let calls = calls(&log);
    println!(
        "{} answers, {} calls in the log",
        answers.len(),
        calls.len()
    );
    for c in &calls {
        println!("{c:?}");
    }
    assert_eq!(calls.len(), answers.len());
    let mut left = calls;
    for (status, answer) in answers {
        println!("{status} {} {}", answer["timings"], answer["error"]);
        let number = |name: &str| answer["timings"][name].as_u64().unwrap();
        let fits = |c: &LogCall| match status {
            200 => {
                matches!(c.status, CallStatus::Ok | CallStatus::Truncated)
                    && c.prompt_tokens == number("prompt_n")
                    && c.reused_tokens == number("cache_n")
                    && c.out_tokens == number("predicted_n")
            }
            400 => c.status == CallStatus::Rejected,
            _ => c.status == CallStatus::Error,
        };
        let at = left
            .iter()
            .position(fits)
            .unwrap_or_else(|| panic!("not in the log: {status} {answer}"));
        left.remove(at);
    }
}

fn ledger(server: &Server) -> Vec<serde_json::Value> {
    let text = std::fs::read_to_string(server.dir.join("ledger")).unwrap_or_default();
    text.lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

/// Gives something up to 5 s to come true, and leaves it to the caller to say what is wrong if it does not.
async fn settled(mut check: impl AsyncFnMut() -> bool) {
    let start = Instant::now();
    while !check().await && start.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Unix time of the start line in a log.
fn log_start(log: &[u8]) -> f64 {
    match dash_engine::log::LogParser::new(0).push(log).first() {
        Some(dash_engine::log::LogEvent::ServerStart { at }) => *at,
        other => panic!("no start line but {other:?}"),
    }
}
