//! `llama-dash`: the web server around dash-core. See docs/API.md.
mod answer;
mod api;
mod gateway;
mod guard;
mod page;

use dash_core::App;
use std::{sync::Arc, time::Duration};

/// Serves until the program ends.
pub async fn serve(app: Arc<App>, listener: tokio::net::TcpListener) -> anyhow::Result<()> {
    // No proxy: llama-server is on this PC. No kept connections: one that has gone stale would lose a call, and calls
    // are never repeated.
    let http = reqwest::Client::builder()
        .no_proxy()
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::none())
        .build()?;
    axum::serve(listener, api::router(api::Shared { app, http })).await?;
    Ok(())
}
