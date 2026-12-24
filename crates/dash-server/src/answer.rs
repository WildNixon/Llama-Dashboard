//! JSON answers in the one shape every path uses.
use axum::{
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use dash_core::No;
use serde::Serialize;
use serde_json::{Value, json};

pub fn with(status: u16, body: &impl Serialize) -> Response {
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let text = serde_json::to_string(body)
        .unwrap_or_else(|_| r#"{"ok":false,"error":"internal error"}"#.into());
    (
        status,
        [
            (header::CONTENT_TYPE, "application/json"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        text,
    )
        .into_response()
}

pub fn json(body: &impl Serialize) -> Response {
    with(200, body)
}

pub fn error(status: u16, why: impl Into<String>) -> Response {
    with(status, &json!({"ok": false, "error": why.into()}))
}

/// An action that failed still answers 200, as the old dashboard did, unless the contract names a status.
pub fn no(why: No) -> Response {
    match why {
        No::Confirm { error, holder } => with(
            409,
            &json!({"ok": false, "needs_confirm": true, "error": error, "holder": holder}),
        ),
        No::NotFound(e) => error(404, e),
        No::Fail(f) if f.log.is_empty() => error(200, f.error),
        No::Fail(f) => with(200, &json!({"ok": false, "error": f.error, "log": f.log})),
    }
}

pub fn from(r: Result<Value, No>) -> Response {
    match r {
        Ok(v) => json(&v),
        Err(n) => no(n),
    }
}
