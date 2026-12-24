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
