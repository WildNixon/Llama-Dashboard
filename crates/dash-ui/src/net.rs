//! Requests to the dashboard's own API.
use serde::de::DeserializeOwned;
use serde_json::Value;
use wasm_bindgen::{JsCast, JsValue};
use wasm_bindgen_futures::JsFuture;
use web_sys::{AbortSignal, Request, RequestCache, RequestInit, Response};

pub const NO_ANSWER: &str =
    "The dashboard did not answer. Check that llama-dash is still running, then try again.";

pub async fn get<T: DeserializeOwned>(path: &str, timeout_ms: u32) -> Result<T, String> {
    let init = RequestInit::new();
    init.set_method("GET");
    init.set_cache(RequestCache::NoStore);
    init.set_signal(Some(&AbortSignal::timeout_with_u32(timeout_ms)));
    let text = send(path, &init).await?;
    // Some shapes carry `ok` and `error`, some do not. A refusal must not turn into a page of zeros.
    let value: Value = serde_json::from_str(&text).map_err(|e| unreadable(path, &e))?;
    if value.get("ok") == Some(&Value::Bool(false))
        && let Some(error) = value.get("error").and_then(Value::as_str)
    {
        return Err(error.to_owned());
    }
    serde_json::from_value(value).map_err(|e| unreadable(path, &e))
}

/// No time limit: loading a model can take minutes, and Stop can always end it.
pub async fn post(path: &str, body: &Value) -> Result<Value, String> {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(&JsValue::from_str(&body.to_string()));
    let headers = web_sys::Headers::new().map_err(|_| NO_ANSWER)?;
    for (name, value) in [("Content-Type", "application/json"), ("X-Llama-Dash", "1")] {
        headers.set(name, value).map_err(|_| NO_ANSWER)?;
    }
    init.set_headers(&headers);
    let text = send(path, &init).await?;
    serde_json::from_str(&text).map_err(|e| unreadable(path, &e))
}

async fn send(path: &str, init: &RequestInit) -> Result<String, String> {
    let request = Request::new_with_str_and_init(path, init).map_err(|_| NO_ANSWER)?;
    let window = web_sys::window().ok_or(NO_ANSWER)?;
    let response = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|_| NO_ANSWER)?;
    let response: Response = response.dyn_into().map_err(|_| NO_ANSWER)?;
    let status = response.status();
    let text = JsFuture::from(response.text().map_err(|_| NO_ANSWER)?)
        .await
        .map_err(|_| NO_ANSWER)?;
    let text = text.as_string().unwrap_or_default();
    if status >= 400 && serde_json::from_str::<Value>(&text).is_err() {
        return Err(format!(
            "The dashboard answered with error {status} to {path}. Its own log has the details."
        ));
    }
    Ok(text)
}

fn unreadable(path: &str, e: &serde_json::Error) -> String {
    format!(
        "The answer from {path} could not be read ({e}). Reload the page: it may be older than the program."
    )
}
