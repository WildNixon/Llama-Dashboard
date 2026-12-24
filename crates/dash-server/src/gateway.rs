//! `/gw/<project>/v1/*`: the project's calls to llama-server, passed through byte for byte.
use crate::{answer, api::Shared};
use axum::{
    body::{Body, Bytes},
    extract::{OriginalUri, Path, State},
    http::{HeaderMap, HeaderName, Method, StatusCode, Uri, header},
    response::Response,
};
use dash_core::{
    App,
    gateway::{Closed, GatewayCall, Pass},
    util,
};
use futures_util::{Stream, StreamExt};
use reqwest::Url;
use serde_json::Value;
use std::{
    pin::Pin,
    sync::Arc,
    task::{Context, Poll},
    time::Instant,
};

/// Headers about one connection rather than the message. `host` and `content-length` are set anew.
const NOT_PASSED: [HeaderName; 9] = [
    header::CONNECTION,
    header::PROXY_AUTHENTICATE,
    header::PROXY_AUTHORIZATION,
    header::TE,
    header::TRAILER,
    header::TRANSFER_ENCODING,
    header::UPGRADE,
    header::HOST,
    header::CONTENT_LENGTH,
];

fn passed(h: &HeaderMap) -> HeaderMap {
    h.iter()
        .filter(|(k, _)| !NOT_PASSED.contains(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

/// The body to send on and the model it names. Only a role makes a change to the body.
fn with_model(app: &App, project: &str, body: Bytes) -> (Bytes, String) {
    let Ok(mut v) = serde_json::from_slice::<Value>(&body) else {
        return (body, String::new());
    };
    let Some(asked) = v.get("model").and_then(Value::as_str).map(str::to_string) else {
        return (body, String::new());
    };
    let model = app.model_of_role(project, &asked);
    if model == asked {
        return (body, model);
    }
    v["model"] = model.clone().into();
    match serde_json::to_vec(&v) {
        Ok(new) => (new.into(), model),
        Err(_) => (body, asked),
    }
}

/// The server's address for a gateway path. None for a path that is not plainly below `/v1/`: the HTTP client works out
/// `..`, and the server may read percent signs again, so nothing that either could take for another path goes on.
fn target(router: &str, uri: &Uri) -> Option<Url> {
    let rest = uri.path().strip_prefix("/gw/")?.split_once('/')?.1;
    let plain = |part: &str| {
        decoded(part).is_some_and(|d| {
            !matches!(d.as_slice(), b"." | b"..")
                && !d
                    .iter()
                    .any(|b| matches!(b, b'/' | b'\\' | b'%') || b.is_ascii_control())
        })
    };
    if !rest.starts_with("v1/") || !rest.split('/').all(plain) {
        return None;
    }
    let mut url = Url::parse(&format!("{router}/{rest}")).ok()?;
    url.set_query(uri.query());
    url.path().starts_with("/v1/").then_some(url)
}

/// With its percent signs read. None when one is not followed by two digits.
fn decoded(part: &str) -> Option<Vec<u8>> {
    let mut out = vec![];
    let mut bytes = part.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let mut digit = || (bytes.next()? as char).to_digit(16);
            (digit()? * 16 + digit()?) as u8
        } else {
            b
        });
    }
    Some(out)
}

pub async fn forward(
    State(s): State<Shared>,
    Path((project, _)): Path<(String, String)>,
    OriginalUri(uri): OriginalUri,
    method: Method,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let Some(to) = target(&s.app.cfg.router_url(), &uri) else {
        return answer::error(
            404,
            "Only plain paths below /gw/<project>/v1/ are passed on. Use the dashboard's own API for anything else.",
        );
    };
    let pass = match s.app.enter_gateway(&project) {
        Ok(p) => p,
        Err(Closed::UnknownProject(e)) => return answer::error(404, e),
        Err(Closed::NotHolder(e)) => return answer::error(409, e),
    };
    // A prompt with pictures can be large; this only keeps a runaway client from using all memory.
    const MOST: usize = 512 << 20;
    let Ok(body) = axum::body::to_bytes(body, MOST).await else {
        return answer::error(
            400,
            "The request body could not be read, or is larger than 512 MB.",
        );
    };
    let (body, model) = with_model(&s.app, &project, body);
    let is_call = method == Method::POST && !model.is_empty();
    let begun = Instant::now();
    let call = GatewayCall {
        project,
        model,
        started: util::now(),
        ..GatewayCall::default()
    };
    let sent = s
        .http
        .request(method, to)
        .headers(passed(&headers))
        .body(body)
        .send()
        .await;
    let answer = match sent {
        Ok(a) => a,
        Err(e) => {
            return answer::error(
                502,
                format!("llama-server did not answer ({e}). The call was not repeated."),
            );
        }
    };
    let streamed = answer
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.starts_with("text/event-stream"));
    let (status, headers) = (answer.status(), passed(answer.headers()));
    let watch = Watch {
        app: s.app.clone(),
        call,
        begun,
        streamed,
        text: Vec::new(),
        record: is_call,
        pass,
    };
    let mut out = Response::new(Body::from_stream(Through {
        inner: answer.bytes_stream().boxed(),
        watch,
    }));
    *out.status_mut() = StatusCode::from_u16(status.as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    *out.headers_mut() = headers;
    out
}

/// The answer on its way. When the client goes away this is dropped, which closes the connection to llama-server and
/// so ends the generation.
struct Through {
    inner: Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>,
    watch: Watch,
}

impl Stream for Through {
    type Item = reqwest::Result<Bytes>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context) -> Poll<Option<Self::Item>> {
        let next = self.inner.poll_next_unpin(cx);
        if let Poll::Ready(Some(Ok(bytes))) = &next {
            self.watch.pass.heard();
            self.watch.look(bytes);
        }
        next
    }
}

/// Looks at the bytes going by, without holding them up.
struct Watch {
    app: Arc<App>,
    call: GatewayCall,
    begun: Instant,
    streamed: bool,
    /// The line being received when streaming; the whole answer otherwise, up to a limit.
    text: Vec<u8>,
    record: bool,
    pass: Pass,
}

impl Watch {
    fn look(&mut self, bytes: &[u8]) {
        const KEPT: usize = 4 << 20;
        if !self.record {
            return;
        }
        for piece in bytes.split_inclusive(|b| *b == b'\n') {
            if self.text.len() + piece.len() <= KEPT {
                self.text.extend_from_slice(piece);
            }
            if self.streamed && piece.ends_with(b"\n") {
                let line = std::mem::take(&mut self.text);
                self.line(&line);
            }
        }
    }

    fn line(&mut self, line: &[u8]) {
        let Some(data) = line.strip_prefix(b"data:") else {
            return;
        };
        let Ok(v) = serde_json::from_slice::<Value>(data) else {
            return;
        };
        if self.call.ttft_ms.is_none() && has_output(&v) {
            self.call.ttft_ms = Some(self.begun.elapsed().as_secs_f64() * 1000.0);
        }
        self.counts(&v);
    }

    /// llama-server adds its own `timings`, which count what the log counts.
    fn counts(&mut self, v: &Value) {
        let n = |k: &str| {
            v.get("timings")
                .and_then(|t| t.get(k))
                .and_then(Value::as_u64)
        };
        self.call.out_tokens = n("predicted_n").or(self.call.out_tokens);
        self.call.prompt_tokens = n("prompt_n").or(self.call.prompt_tokens);
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        if !self.record {
            return;
        }
        if !self.streamed
            && let Ok(v) = serde_json::from_slice::<Value>(&self.text)
        {
            self.counts(&v);
        }
        self.call.ended = util::now();
        self.app.gateway_done(std::mem::take(&mut self.call));
    }
}

/// Whether a streamed piece carries output. Chat streams open with a piece that only names the role.
fn has_output(v: &Value) -> bool {
    let some = |v: Option<&Value>| match v {
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        _ => false,
    };
    // The newer /v1/responses and /v1/messages streams put the text in `delta`.
    let delta = |d: &Value| {
        some(Some(d))
            || [
                "content",
                "reasoning_content",
                "tool_calls",
                "text",
                "thinking",
                "partial_json",
            ]
            .iter()
            .any(|k| some(d.get(k)))
    };
    let choice = |c: &Value| some(c.get("text")) || c.get("delta").is_some_and(delta);
    some(v.get("content"))
        || v.get("delta").is_some_and(delta)
        || v.get("choices")
            .and_then(Value::as_array)
            .is_some_and(|c| c.iter().any(choice))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_path_keeps_its_letters() {
        let to = |p: &str| {
            let uri: Uri = format!("/gw/one/{p}").parse().unwrap();
            target("http://h:1", &uri).map(|u| u.to_string())
        };
        let same = |p: &str| assert_eq!(to(p), Some(format!("http://h:1/{p}")));
        same("v1/chat/completions");
        same("v1/models/a%20b?x=%2e%2e/&y=1");
        same("v1/a..b/...");
        for p in ["v1/a%2", "v1/%zz", "v1/a%00", "v1", "v2/x", "v1x/y"] {
            assert_eq!(to(p), None, "{p}");
        }
    }

    #[test]
    fn the_first_piece_with_output() {
        let chat = |d: Value| json!({"choices": [{"delta": d}]});
        assert!(!has_output(&chat(
            json!({"role": "assistant", "content": null})
        )));
        assert!(!has_output(&chat(
            json!({"role": "assistant", "content": ""})
        )));
        assert!(has_output(&chat(json!({"content": "a"}))));
        assert!(has_output(&chat(json!({"reasoning_content": "a"}))));
        assert!(has_output(&json!({"choices": [{"text": "a"}]})));
        assert!(!has_output(&json!({"choices": [], "usage": {}})));
        assert!(has_output(
            &json!({"type": "content_block_delta", "delta": {"text": "a"}})
        ));
    }
}
