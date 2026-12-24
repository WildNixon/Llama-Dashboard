//! A stand-in for llama-server that needs no model and no graphics card. See docs/FAKE_LLAMA.md.
mod args;
mod config;
mod engine;
mod fit;
mod ledger;
mod log;
mod model;
mod reply;
mod router;
mod words;

use axum::{Router, serve::ListenerExt};
use config::{Build, Config};
use std::time::Duration;
use tokio::net::TcpListener;

#[tokio::main]
async fn main() {
    log::start_clock();
    let mut arguments = std::env::args();
    let exe = arguments.next().unwrap_or_default();
    let given: Vec<String> = arguments.collect();
    let options = args::parse(&given);
    let code = if options.contains_key("version") {
        let text = match Config::read().build {
            Build::B9524 => "version: 9524 (59917d392)",
            Build::B13681 => "version: 1.2.0-dev (build 13681, commit 1d113fe07)",
        };
        eprintln!("{text}\nbuilt with nothing (fake-llama-server)");
        0
    } else if fit::wanted(&exe, &options) {
        fit::run(&options)
    } else if options.contains_key("model") {
        model::run(&options).await
    } else {
        router::run(&options).await
    };
    // Not a return: a thread may still be blocked on stdin.
    std::process::exit(code);
}

/// Err is the exit code. The line is llama-server's own.
async fn bind(host: &str, port: u16, build: Build, router: bool) -> Result<TcpListener, i32> {
    match TcpListener::bind((host, port)).await {
        Ok(listener) => Ok(listener),
        Err(e) => {
            let text =
                format!("couldn't bind HTTP server socket, hostname: {host}, port: {port} ({e})");
            log::srv('E', "start", &text);
            let who = if build == Build::B9524 {
                "llama_server"
            } else if router {
                "server_run_r"
            } else {
                "server_run_i"
            };
            log::srv('E', who, "exiting due to HTTP server error");
            Err(1)
        }
    }
}

async fn serve(listener: TcpListener, routes: Router) {
    let listener = listener.tap_io(|io| {
        // Small streamed pieces must not wait for each other.
        let _ = io.set_nodelay(true);
    });
    if let Err(e) = axum::serve(listener, routes).await {
        log::srv('E', "start", &format!("HTTP server stopped: {e}"));
    }
}

/// Returns when the process is asked to stop from outside.
async fn stop_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = terminate.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    if tokio::signal::ctrl_c().await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn pause(ms: u64) {
    tokio::time::sleep(Duration::from_millis(ms)).await;
}
