//! Who may talk to us: this PC's own browser on our own address, and programs that say so.
use crate::{answer, api::Shared};
use axum::{
    extract::{Request, State},
    http::{HeaderMap, Method, header},
    middleware::Next,
    response::Response,
};
use futures_util::FutureExt;

fn one(h: &HeaderMap, name: impl header::AsHeaderName) -> &str {
    h.get(name)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
}

/// Why a request is refused, if it is. A web page elsewhere can make a browser send us requests, but cannot fake `Host`,
/// `Origin` or our own header.
fn refuse(port: u16, method: &Method, path: &str, h: &HeaderMap) -> Option<&'static str> {
    let names = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !names.iter().any(|n| n == one(h, header::HOST)) {
        return Some("bad host");
    }
    let foreign = h.get(header::ORIGIN).is_some_and(|o| {
        !names
            .iter()
            .any(|n| o.to_str().ok().and_then(|o| o.strip_prefix("http://")) == Some(n))
    });
    let gateway = path.starts_with("/gw/");
    if gateway && foreign {
        return Some("forbidden: calls through the gateway may not come from another web page");
    }
    let changes = *method != Method::GET && *method != Method::HEAD;
    if !gateway && changes && (foreign || one(h, "x-llama-dash") != "1") {
        return Some("forbidden: send the header X-Llama-Dash: 1, and no foreign Origin");
    }
    None
}

pub async fn guard(State(s): State<Shared>, req: Request, next: Next) -> Response {
    match refuse(
        s.app.cfg.dashboard_port,
        req.method(),
        req.uri().path(),
        req.headers(),
    ) {
        Some(why) => answer::error(403, why),
        None if req.uri().path().starts_with("/api/") => {
            // A fault in our own code must not leave the page without an answer.
            let run = std::panic::AssertUnwindSafe(next.run(req)).catch_unwind();
            match run.await {
                Ok(r) => with_ok(r).await,
                Err(_) => answer::error(
                    500,
                    "Internal error: this request failed unexpectedly. See logs/launcher.log and try again.",
                ),
            }
        }
        None => next.run(req).await,
    }
}

/// Refusals that come from the web framework itself, such as a body that is too large, are plain text. Every answer
/// of ours is JSON with `ok`.
async fn with_ok(r: Response) -> Response {
    let json = r
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|t| t.as_bytes().starts_with(b"application/json"));
    let status = r.status();
    if json || !(status.is_client_error() || status.is_server_error()) {
        return r;
    }
    let text = axum::body::to_bytes(r.into_body(), 4096)
        .await
        .unwrap_or_default();
    let why = match String::from_utf8_lossy(&text).trim() {
        "" => "the request was refused".to_string(),
        t => t.to_string(),
    };
    answer::error(status.as_u16(), why)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(method: Method, path: &str, headers: &[(&'static str, &str)]) -> bool {
        let mut h = HeaderMap::new();
        for (k, v) in headers {
            h.insert(*k, v.parse().unwrap());
        }
        refuse(8780, &method, path, &h).is_none()
    }

    #[tokio::test]
    async fn a_refusal_by_the_framework_gets_ok_too() {
        use axum::response::IntoResponse;
        let plain = (
            axum::http::StatusCode::PAYLOAD_TOO_LARGE,
            "length limit exceeded",
        );
        let r = with_ok(plain.into_response()).await;
        assert_eq!(r.status(), 413);
        let body = axum::body::to_bytes(r.into_body(), 999).await.unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"ok": false, "error": "length limit exceeded"})
        );
        // A page, such as a run's report, passes as it is.
        let page = with_ok(axum::response::Html("<p>").into_response()).await;
        let body = axum::body::to_bytes(page.into_body(), 999).await.unwrap();
        assert_eq!(&body[..], b"<p>");
    }

    #[test]
    fn hosts_origins_and_the_header() {
        let ok = ("host", "127.0.0.1:8780");
        let ours = ("x-llama-dash", "1");
        assert!(asked(Method::GET, "/api/state", &[ok]));
        assert!(asked(
            Method::GET,
            "/api/state",
            &[("host", "localhost:8780")]
        ));
        for bad in [
            "evil.example",
            "127.0.0.1",
            "127.0.0.1:8781",
            "localhost:8780.evil.example",
        ] {
            assert!(!asked(Method::GET, "/api/state", &[("host", bad)]), "{bad}");
            assert!(
                !asked(Method::POST, "/gw/a/v1/completions", &[("host", bad)]),
                "{bad}"
            );
        }
        assert!(!asked(Method::GET, "/api/state", &[]));
        assert!(!asked(Method::POST, "/api/server/stop", &[ok]));
        assert!(asked(Method::POST, "/api/server/stop", &[ok, ours]));
        assert!(asked(
            Method::POST,
            "/api/server/stop",
            &[ok, ours, ("origin", "http://localhost:8780")]
        ));
        for bad in [
            "http://evil.example",
            "null",
            "https://127.0.0.1:8780",
            "http://127.0.0.1:87800",
        ] {
            assert!(
                !asked(
                    Method::POST,
                    "/api/server/stop",
                    &[ok, ours, ("origin", bad)]
                ),
                "{bad}"
            );
            assert!(
                !asked(Method::POST, "/gw/a/v1/completions", &[ok, ("origin", bad)]),
                "{bad}"
            );
        }
        assert!(asked(Method::POST, "/gw/a/v1/completions", &[ok]));
    }
}
