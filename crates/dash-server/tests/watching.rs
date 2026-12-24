//! What the page is told by itself: activity, spills and findings, each in good time.
mod common;
use common::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const SOON: Duration = Duration::from_millis(1200);

#[tokio::test]
async fn idle_as_soon_as_a_call_is_over() {
    for build in ["b9524", "b13681"] {
        let d = Dash::new(json!({})).await;
        // Its /slots waits while a prompt is read, as the real one's does.
        d.fake(json!({"build": build, "slots_block": build == "b9524", "prompt_tps": 1000, "gen_tps": 60}));
        d.act("/api/profile/apply", json!({"name": "small"})).await;
        for out in [3, 40, 60] {
            d.generate(A, 1800, out).await;
            let begun = Instant::now();
            loop {
                let m = d.model(A).await;
                if m["activity"] == "idle" && m["stats"]["busy"] == 0 {
                    break;
                }
                assert!(
                    begun.elapsed() < SOON,
                    "{build}, {out} tokens: still {}",
                    m["activity"]
                );
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            tokio::time::sleep(Duration::from_millis(400)).await;
            assert_eq!(d.model(A).await["activity"], "idle", "{build}");
        }
    }
}

async fn finds(d: &Dash, id: &str) {
    d.state_where(&format!("the finding {id}"), 8, |s| {
        !find(&s["findings"], "id", id).is_null()
    })
    .await;
}

#[tokio::test]
async fn a_slowdown_and_wasted_reading_are_found_in_time() {
    let d = Dash::new(json!({})).await;
    d.fake(json!({"gen_tps": 600}));
    d.act("/api/profile/apply", json!({"name": "small"})).await;
    for _ in 0..14 {
        d.generate(A, 5, 40).await;
    }
    d.fake(json!({"gen_tps": 90}));
    for _ in 0..6 {
        d.generate(A, 5, 40).await;
    }
    finds(&d, "slow_output").await;
    d.fake(json!({"gen_tps": 600}));
    for _ in 0..16 {
        d.generate(B, 700, 5).await;
    }
    finds(&d, "low_reuse").await;
}

/// Linux only: elsewhere the card cannot be made up.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_spill_is_a_finding_and_a_notice() {
    for in_a_run in [false, true] {
        let mut d = Dash::folder(json!({}));
        d.launch_with("LLAMA_DASH_FAKE_GPU", d.path("card.json"))
            .await;
        d.project("one", "allow_unattended = true", "");
        if in_a_run {
            d.leased("one", json!({})).await;
        } else {
            d.act("/api/server/start", json!({})).await;
            d.load(A).await;
        }
        let port = d.model(A).await["port"].as_u64().unwrap().to_string();
        let shared = |mib: f64| {
            d.write(
                "card.json",
                &json!({"gpus": [{"name": "x", "used_mib": 5000.0, "total_mib": 10240.0}],
                    "memory": {port.clone(): [5000.0, mib]}})
                .to_string(),
            )
        };
        let told = |s: &serde_json::Value| {
            let notices = s["notices"].as_array().unwrap();
            let notice = notices
                .iter()
                .any(|n| n.as_str().unwrap().contains("does not fit on the card"));
            (!find(&s["findings"], "id", "spill").is_null(), notice)
        };
        shared(250.0);
        d.state_where("the memory is read", 5, |s| {
            find(&s["models"], "id", A)["vram_shared_mib"] == 250.0
        })
        .await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        assert_eq!(told(&d.state().await), (false, false));
        shared(2500.0);
        d.state_where("a finding and a notice", 5, |s| told(s) == (true, true))
            .await;
        shared(20.0);
        d.state_where("both are gone", 6, |s| told(s) == (false, false))
            .await;
    }
}

#[tokio::test]
async fn the_last_minutes_of_a_model() {
    for build in ["b9524", "b13681"] {
        let d = Dash::new(json!({"extra_args": ["--models-memory-margin", "1024"]})).await;
        d.fake(json!({"build": build, "gen_tps": 60, "draft_accept": 0.5}));
        d.act("/api/profile/apply", json!({"name": "small"})).await;
        // One slot, so the second has to wait about 2 s.
        let both = async { tokio::join!(d.generate(A, 40, 120), d.generate(A, 40, 120)) };
        let watch = d.state_where("a queue", 8, |s| {
            let m = find(&s["models"], "id", A);
            let slot = &m["stats"]["slots"][0];
            m["stats"]["waits"]["now"].is_number()
                && slot["phase"] == "writing"
                && slot["params"]["n_predict"] == 120
        });
        tokio::join!(both, watch);
        d.until("the end of both", 5, async || {
            let s = &d.model(A).await["stats"];
            // Two calls and the test generation before them.
            let read = s["tokens_out"].as_u64() > Some(240) && s["busy"] == 0;
            read && d.calls().await.iter().filter(|c| c["model"] == A).count() == 3
        })
        .await;
        let m = d.model(A).await;
        let s = &m["stats"];
        assert!(s["waits"]["now"].is_null(), "{s}");
        let longest = s["waits"]["longest"].as_f64().unwrap();
        assert!((0.9..4.0).contains(&longest), "{s}");
        let truth = d.ledger();
        let sum = |k: &str| -> u64 {
            let ours = truth.iter().filter(|r| r["model"] == A);
            ours.filter_map(|r| r[k].as_u64()).sum()
        };
        assert_eq!(s["drafted"], sum("draft"), "{build}: {s}");
        assert_eq!(s["draft_accepted"], sum("draft_accepted"), "{build}: {s}");
        assert_eq!(s["ctx_peak"], 159, "{build}: {s}");
        assert!(s["busy_per_decode"].as_f64() >= Some(1.0), "{build}: {s}");
        let slot = &s["slots"][0];
        assert_eq!(
            (&slot["phase"], &slot["params"]),
            (&json!("idle"), &json!(null))
        );
        if build == "b9524" {
            assert!(m["memory"].is_null(), "{m}");
        } else {
            // 1 MiB of model, 4096 / 32 for its context, 100 to work in.
            assert_eq!(
                m["memory"],
                json!({"status": "measured", "loaded_mib": 229.0, "fixed_mib": 101.0, "mib_per_token": 0.03125})
            );
        }

        let h = d.ok("/api/history").await;
        assert_eq!(h["seconds"], 900);
        let mine = &h["models"][A];
        let len = |v: &serde_json::Value| v.as_array().map_or(0, Vec::len);
        assert!(len(&mine["t"]) >= 3, "{h}");
        for list in [&mine["tps"], &mine["queued"], &mine["slots"][0]] {
            assert_eq!(len(list), len(&mine["t"]), "{h}");
        }
        let has =
            |list: &serde_json::Value, v: serde_json::Value| list.as_array().unwrap().contains(&v);
        assert!(
            has(&mine["queued"], json!(1)) && has(&mine["slots"][0], json!(2)),
            "{h}"
        );
        assert_eq!(len(&h["models"][B]["slots"]), 2, "{h}");

        let calls = d.calls().await;
        assert!(
            calls
                .iter()
                .all(|c| c["cached_tokens"] == c["reused_tokens"])
        );
        let state = d.state().await;
        let events = state["events"].as_array().unwrap();
        assert!(!events.is_empty() && events.len() <= 60);
        assert!(
            events
                .iter()
                .all(|e| len(e) == 2 && e[0].as_str().unwrap().len() == 8)
        );

        d.act("/api/models/unload", json!({"model": A})).await;
        d.until_status(A, "unloaded").await;
        let h = d.ok("/api/history").await;
        assert!(h["models"][A].is_null() && !h["models"][B].is_null(), "{h}");
    }
}

#[tokio::test]
async fn trouble_with_the_database_is_said_once_and_again_when_it_is_over() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    let tables = |from: &str, to: &str| {
        for t in ["calls", "samples"] {
            d.sql(&format!("ALTER TABLE {t}{from} RENAME TO {t}{to}"));
        }
    };
    tables("", "_away");
    d.generate(A, 5, 20).await;
    tokio::time::sleep(Duration::from_secs(8)).await;
    let log = d.read("logs/launcher.log");
    let said = log.lines().filter(|l| l.contains("dash.db")).count();
    assert!((1..=4).contains(&said), "{said} lines:\n{log}");
    let notices = |s: &Value| s["notices"].to_string().contains("dash.db");
    assert!(notices(&d.state().await));
    tables("_away", "");
    d.until("the call is stored after all", 5, async || {
        d.calls().await.len() == 1
    })
    .await;
    d.state_where("the notice is gone", 50, |s| !notices(s))
        .await;
    let log = d.read("logs/launcher.log");
    assert!(log.contains("dash.db can be written again"), "{log}");
}

/// The page shows the speed of the last call beside the activity. The speed comes from the log, whose last line
/// can arrive a moment after the model's own counters, above all on Windows.
#[tokio::test]
async fn the_speed_of_a_call_comes_with_its_end() {
    let d = Dash::new(json!({})).await;
    d.act("/api/server/start", json!({})).await;
    d.load(A).await;
    for (n, tps) in (1..).zip([100, 300, 100, 300, 100, 300]) {
        d.fake(json!({"gen_tps": tps}));
        d.generate(A, 5, 60).await;
        d.state_where("idle, with the speed of this call", 2, |s| {
            let m = find(&s["models"], "id", A);
            let fast = m["stats"]["tps_avg"].as_f64().map(|t| t > 180.0);
            m["activity"] == "idle"
                && m["stats"]["tokens_out"] == n * 60
                && fast == Some(tps == 300)
        })
        .await;
    }
}
