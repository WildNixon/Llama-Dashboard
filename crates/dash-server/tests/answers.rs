//! Every /api answer is JSON with `ok`, also when it is a refusal or the request makes no sense.
mod common;
use common::*;
use serde_json::{Value, json};

const READ: &[&str] = &[
    "ping",
    "state",
    "profiles",
    "profile/ready",
    "profile/ready?name=nope",
    "calls",
    "calls?run=x",
    "projects",
    "lease",
    "lease?id=nope",
    "runs",
    "runs?n=x",
    "runs/1",
    "runs/x",
    "runs/x/report",
    "runs/compare",
    "runs/compare?a=1&b=2",
    "history",
    "history?metric=tps",
    "history?metric=nope",
    "reuse",
    "reuse?days=7",
    "reuse?days=x",
    "reuse?days=0",
    "reuse?project=%FF%FE",
    "bench",
    "nope",
    "fit",
    "probe",
];
const CHANGE: &[&str] = &[
    "projects/import",
    "server/start",
    "models/load",
    "models/unload",
    "models/unload-all",
    "models/settings",
    "models/rescan",
    "profile/apply",
    "watched/stop",
    "lease",
    "lease/renew",
    "lease/release",
    "lease/allow",
    "lease/deny",
    "fit",
    "probe",
    "bench",
    "bench/start",
    "bench/cancel",
    "nope",
    "server/stop",
];

async fn answer(what: &str, r: reqwest::RequestBuilder) -> (u16, bool) {
    let r = r.send().await.unwrap();
    let status = r.status().as_u16();
    let text = r.text().await.unwrap();
    let v: Value = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{what}: {e}: {text:?}"));
    let ok = v["ok"]
        .as_bool()
        .unwrap_or_else(|| panic!("{what}: no ok: {v}"));
    assert!(
        ok || v["error"].as_str().is_some_and(|e| !e.is_empty()),
        "{what}: no reason: {v}"
    );
    (status, ok)
}

#[tokio::test]
async fn every_answer_has_ok() {
    let d = Dash::new(json!({})).await;
    let post = |path: &str, body: Vec<u8>| {
        d.http
            .post(d.url(&format!("/api/{path}")))
            .header("X-Llama-Dash", "1")
            .body(body)
    };
    let fit = json!({"model": A, "ctx": 4096}).to_string().into_bytes();
    let probe = json!({"model": A, "prompt": "a", "n_predict": 3})
        .to_string()
        .into_bytes();
    // Stopped, and with a model loaded.
    for loaded in [false, true] {
        for path in READ {
            answer(path, d.http.get(d.url(&format!("/api/{path}")))).await;
        }
        for (path, body) in [("fit", &fit), ("probe", &probe)] {
            let (_, ok) = answer(path, post(path, body.clone())).await;
            assert_eq!(ok, loaded || path == "fit", "{path}");
        }
        for path in CHANGE {
            if loaded && path.starts_with("server") {
                continue;
            }
            for body in [
                "",
                "{",
                "[]",
                "null",
                r#"{"model": 5, "profile": {}, "id": []}"#,
            ] {
                answer(path, post(path, body.into())).await;
            }
        }
        let foreign = d.http.post(d.url("/api/fit")).body(fit.clone());
        assert_eq!(answer("no header", foreign).await, (403, false));
        d.act("/api/server/start", json!({})).await;
        d.load(A).await;
    }
}
