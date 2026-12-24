//! Bodies of answers, in llama-server's shapes.
use crate::config::Build;
use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

pub const TASK_HEADER: &str = "x-fake-task";

/// `task` -1 when the answer needed no task.
pub fn json(status: u16, task: i64, body: Value) -> Response {
    with_type(
        status,
        task,
        "application/json; charset=utf-8",
        body.to_string(),
    )
}

pub fn with_type(status: u16, task: i64, kind: &'static str, body: impl Into<Body>) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = (status, body.into()).into_response();
    let headers = response.headers_mut();
    headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    headers.insert(header::SERVER, HeaderValue::from_static("llama.cpp"));
    headers.insert(TASK_HEADER, HeaderValue::from(task));
    response
}

pub fn error(status: u16, task: i64, kind: &str, message: &str) -> Response {
    json(status, task, error_body(status, kind, message))
}

pub fn error_body(status: u16, kind: &str, message: &str) -> Value {
    json!({"error": {"code": status, "message": message, "type": kind}})
}

pub fn invalid(message: &str) -> Response {
    error(400, -1, "invalid_request_error", message)
}

pub fn not_found() -> Response {
    let body =
        json!({"error": {"message": "File Not Found", "type": "not_found_error", "code": 404}});
    json(404, -1, body)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// /completion
    Plain,
    /// /v1/completions
    Text,
    /// /v1/chat/completions
    Chat,
}

/// One output token with its candidates, most likely first.
#[derive(Debug, Clone, Default)]
pub struct Token {
    pub text: String,
    pub p: f64,
    pub others: Vec<(String, f64)>,
}

#[derive(Debug, Clone, Default)]
pub struct Timings {
    pub cached: u64,
    pub prompt_n: u64,
    pub prompt_ms: f64,
    pub out_n: u64,
    pub out_ms: f64,
    pub draft: Option<Draft>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Draft {
    pub batches: u64,
    pub tokens: u64,
    pub accepted: u64,
}

impl Draft {
    /// llama-server's default.
    const BATCH: u64 = 3;

    /// What drafting looks like for `out` tokens. Each batch gives its accepted tokens and one more, and the first
    /// token of a call comes with the prompt.
    pub fn plan(share: f64, out: u64) -> Option<Self> {
        let left = out.checked_sub(1).filter(|n| *n > 0 && share > 0.0)?;
        let whole = (left as f64 / (Self::BATCH as f64 * share + 1.0)) as u64;
        let (batches, tokens) = match whole {
            0 => (1, left.min(Self::BATCH)),
            n => (n, n * Self::BATCH),
        };
        let accepted = (tokens as f64 * share).round() as u64;
        Some(Draft {
            batches,
            tokens,
            accepted,
        })
    }
}

impl Timings {
    /// (ms per token, tokens per second) of the output. The newer build leaves the first token out, as it comes
    /// with the prompt.
    pub fn out_rate(&self, build: Build) -> (f64, f64) {
        let n = match build {
            Build::B9524 => self.out_n,
            Build::B13681 => self.out_n.saturating_sub(1),
        };
        rate(n, self.out_ms)
    }

    pub fn prompt_rate(&self) -> (f64, f64) {
        rate(self.prompt_n, self.prompt_ms)
    }

    fn json(&self, build: Build) -> Value {
        let (prompt_each, prompt_tps) = self.prompt_rate();
        let (out_each, out_tps) = self.out_rate(build);
        let mut out = json!({
            "cache_n": self.cached,
            "prompt_n": self.prompt_n,
            "prompt_ms": self.prompt_ms,
            "prompt_per_token_ms": prompt_each,
            "prompt_per_second": prompt_tps,
            "predicted_n": self.out_n,
            "predicted_ms": self.out_ms,
            "predicted_per_token_ms": out_each,
            "predicted_per_second": out_tps,
        });
        if let Some(draft) = self.draft {
            out["draft_n"] = json!(draft.tokens);
            out["draft_n_accepted"] = json!(draft.accepted);
        }
        out
    }
}

fn rate(n: u64, ms: f64) -> (f64, f64) {
    if n == 0 || ms <= 0.0 {
        return (0.0, 0.0);
    }
    (ms / n as f64, n as f64 * 1000.0 / ms)
}

/// Everything about one finished task that an answer shows.
#[derive(Debug, Clone)]
pub struct Finished {
    pub index: usize,
    pub slot: usize,
    pub tokens: Vec<Token>,
    pub prompt: String,
    pub prompt_total: u64,
    pub held: u64,
    pub truncated: bool,
    pub timings: Timings,
}

pub struct Shape<'a> {
    pub api: Api,
    pub build: Build,
    pub model: &'a str,
    pub id: &'a str,
    pub created: u64,
    pub n_predict: i64,
    pub n_probs: usize,
}

impl Shape<'_> {
    fn envelope(&self, object: &str) -> Value {
        json!({
            "created": self.created,
            "model": self.model,
            "system_fingerprint": self.build.info(),
            "object": object,
            "id": self.id,
        })
    }

    fn usage(&self, done: &[Finished]) -> Value {
        let prompt = done.first().map_or(0, |f| f.prompt_total);
        let out: u64 = done.iter().map(|f| f.timings.out_n).sum();
        json!({
            "completion_tokens": out,
            "prompt_tokens": prompt,
            "total_tokens": prompt + out,
            "prompt_tokens_details": {"cached_tokens": done.first().map_or(0, |f| f.timings.cached)},
        })
    }

    fn logprobs(&self, tokens: &[Token]) -> Value {
        let entry = |text: &str, p: f64| json!({"id": token_id(text), "token": text, "bytes": text.as_bytes(), "logprob": p.max(1e-30).ln()});
        tokens
            .iter()
            .map(|t| {
                let mut one = entry(&t.text, t.p);
                one["top_logprobs"] = t.others.iter().map(|(text, p)| entry(text, *p)).collect();
                one
            })
            .collect()
    }

    fn plain(&self, f: &Finished, streamed: bool) -> Value {
        let text: String = f.tokens.iter().map(|t| t.text.as_str()).collect();
        let mut out = json!({
            "index": f.index,
            "content": if streamed { "" } else { &text },
            "tokens": [],
            "id_slot": f.slot,
            "stop": true,
            "model": self.model,
            "tokens_predicted": f.timings.out_n,
            "tokens_evaluated": f.prompt_total,
            "generation_settings": {
                "n_predict": self.n_predict, "max_tokens": self.n_predict, "stream": streamed, "n_probs": self.n_probs,
            },
            "prompt": f.prompt,
            "has_new_line": false,
            "truncated": f.truncated,
            "stop_type": "limit",
            "stopping_word": "",
            "tokens_cached": f.held,
            "timings": f.timings.json(self.build),
        });
        if self.n_probs > 0 && !streamed {
            out["completion_probabilities"] = self.logprobs(&f.tokens);
        }
        out
    }

    fn choice(&self, f: &Finished) -> Value {
        let text: String = f.tokens.iter().map(|t| t.text.as_str()).collect();
        let logprobs = match self.n_probs {
            0 => Value::Null,
            _ => json!({"content": self.logprobs(&f.tokens)}),
        };
        match self.api {
            Api::Chat => {
                let mut choice = json!({
                    "finish_reason": "length",
                    "index": f.index,
                    "message": {"role": "assistant", "content": text},
                });
                if !logprobs.is_null() {
                    choice["logprobs"] = logprobs;
                }
                choice
            }
            _ => {
                json!({"text": text, "index": f.index, "logprobs": logprobs, "finish_reason": "length"})
            }
        }
    }

    /// The whole answer of a request that does not stream.
    pub fn whole(&self, done: &[Finished]) -> Value {
        if self.api == Api::Plain {
            let mut all: Vec<Value> = done.iter().map(|f| self.plain(f, false)).collect();
            return if all.len() == 1 {
                all.remove(0)
            } else {
                Value::Array(all)
            };
        }
        let object = match self.api {
            Api::Chat => "chat.completion",
            _ => "text_completion",
        };
        let mut out = self.envelope(object);
        out["choices"] = done.iter().map(|f| self.choice(f)).collect();
        out["usage"] = self.usage(done);
        out["timings"] = done
            .first()
            .map_or(Value::Null, |f| f.timings.json(self.build));
        out
    }

    /// What a stream starts with, before any token.
    pub fn stream_head(&self, index: usize) -> Option<Value> {
        (self.api == Api::Chat).then(|| {
            let mut out = self.envelope("chat.completion.chunk");
            out["choices"] = json!([{"finish_reason": null, "index": index,
                "delta": {"role": "assistant", "content": null}}]);
            out
        })
    }

    pub fn stream_token(&self, index: usize, token: &Token, n: u64, prompt_total: u64) -> Value {
        let logprobs = (self.n_probs > 0).then(|| self.logprobs(std::slice::from_ref(token)));
        match self.api {
            Api::Plain => {
                let mut out = json!({
                    "index": index, "content": token.text, "tokens": [token_id(&token.text)], "stop": false,
                    "id_slot": -1, "tokens_predicted": n, "tokens_evaluated": prompt_total,
                });
                if let Some(probs) = logprobs {
                    out["completion_probabilities"] = probs;
                }
                out
            }
            Api::Text => {
                let mut out = self.envelope("text_completion");
                let logprobs = logprobs.map(|content| json!({"content": content}));
                out["choices"] = json!([{"text": token.text, "index": index, "logprobs": logprobs,
                    "finish_reason": null}]);
                out
            }
            Api::Chat => {
                let mut out = self.envelope("chat.completion.chunk");
                let mut choice = json!({"finish_reason": null, "index": index, "delta": {"content": token.text}});
                if let Some(content) = logprobs {
                    choice["logprobs"] = json!({"content": content});
                }
                out["choices"] = json!([choice]);
                out
            }
        }
    }

    /// What follows the last token of one task.
    pub fn stream_tail(&self, f: &Finished, include_usage: bool) -> Vec<Value> {
        match self.api {
            Api::Plain => vec![self.plain(f, true)],
            Api::Text => {
                let mut out = self.envelope("text_completion");
                out["choices"] = json!([{"text": "", "index": f.index, "logprobs": null, "finish_reason": "length"}]);
                out["usage"] = self.usage(std::slice::from_ref(f));
                out["timings"] = f.timings.json(self.build);
                vec![out]
            }
            Api::Chat => {
                let mut end = self.envelope("chat.completion.chunk");
                end["choices"] =
                    json!([{"finish_reason": "length", "index": f.index, "delta": {}}]);
                if !include_usage {
                    end["timings"] = f.timings.json(self.build);
                    return vec![end];
                }
                let mut usage = self.envelope("chat.completion.chunk");
                usage["choices"] = json!([]);
                usage["usage"] = self.usage(std::slice::from_ref(f));
                usage["timings"] = f.timings.json(self.build);
                vec![end, usage]
            }
        }
    }
}

fn token_id(text: &str) -> u64 {
    crate::words::hash(text) % 32000
}

#[cfg(test)]
mod tests {
    use super::Draft;

    #[test]
    fn a_draft_never_gives_more_than_the_output() {
        assert_eq!(Draft::plan(0.0, 100), None);
        assert_eq!(Draft::plan(0.5, 1), None);
        for share in [0.01, 0.3, 0.5, 0.75, 1.0] {
            for out in 2..400 {
                let d = Draft::plan(share, out).unwrap();
                assert!(
                    d.accepted <= d.tokens && d.accepted < out,
                    "{share} {out} {d:?}"
                );
                assert!((d.accepted as f64 - d.tokens as f64 * share).abs() <= 0.5);
            }
        }
    }
}
