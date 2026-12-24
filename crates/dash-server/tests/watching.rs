//! What the page is told by itself: activity, spills and findings, each in good time.
mod common;
use common::*;
use serde_json::json;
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
