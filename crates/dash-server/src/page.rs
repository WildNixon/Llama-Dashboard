//! The page, compiled into the program.
use axum::{
    http::{HeaderName, StatusCode, header},
    response::{IntoResponse, Response},
};

include!(concat!(env!("OUT_DIR"), "/page.rs"));

/// The old dashboard's page, unchanged.
static CLASSIC: &[u8] = include_bytes!("../../../index.html");

const NO_PAGE: &str = "<!DOCTYPE html><html lang=\"en\"><meta charset=\"utf-8\"><title>Llama Dashboard</title>\
<body style=\"font-family:sans-serif;max-width:40em;margin:3em auto\"><h1>Llama Dashboard</h1>\
<p>This program was built without its new page. Everything else works.</p>\
<p>Use the <a href=\"/classic\">classic page</a>, or build <code>crates/dash-ui</code> and then the program again.</p>";

fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "wasm" => "application/wasm",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ico" => "image/x-icon",
        "json" => "application/json",
        "woff2" => "font/woff2",
        _ => "application/octet-stream",
    }
}

/// Only our own files, and nothing written into the page itself.
const POLICY: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self'; connect-src 'self'";

fn send(name: &str, body: impl IntoResponse) -> Response {
    let headers: [(HeaderName, &str); 3] = [
        (header::CONTENT_TYPE, mime(name)),
        // The program changes the files when it is updated, and the page is on this PC: nothing to gain from a cache.
        (header::CACHE_CONTROL, "no-store"),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
    ];
    (headers, body).into_response()
}

pub async fn index() -> Response {
    find("index.html").unwrap_or_else(|| send("index.html", NO_PAGE))
}

pub async fn classic() -> Response {
    send("index.html", CLASSIC)
}

/// A file of the page by its path without the leading slash.
pub fn find(name: &str) -> Option<Response> {
    FILES.iter().find(|(n, _)| *n == name).map(|(n, bytes)| {
        ([(header::CONTENT_SECURITY_POLICY, POLICY)], send(n, *bytes)).into_response()
    })
}

pub fn html(text: String) -> Response {
    (StatusCode::OK, send("report.html", text)).into_response()
}
