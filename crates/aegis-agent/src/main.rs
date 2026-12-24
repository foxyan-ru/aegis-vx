//! In-machine agent: eBPF flight recorder (`aya`) + crash catcher + HTTP endpoints.
//!
//! Scaffold only: the recorder lands after Gate 5 proves eBPF loads inside an OCI
//! machine. The crash catcher (`core_pattern` pipe program) lands on day 29.

use aegis_core::protocol::EventRecord;
use axum::{routing::get, Json, Router};
use tracing_subscriber::EnvFilter;

async fn health() -> &'static str {
    "ok"
}

async fn events() -> Json<Vec<EventRecord>> {
    // TODO(day 30): return the in-memory ring filled by the aya eBPF recorder.
    Json(Vec::new())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let bind = std::env::var("AEGIS_AGENT_BIND").unwrap_or_else(|_| "0.0.0.0:9100".to_string());
    let app = Router::new()
        .route("/health", get(health))
        .route("/events", get(events));

    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!(%bind, "aegis-agent listening (recorder scaffold; aya eBPF lands after Gate 5)");
    axum::serve(listener, app).await?;
    Ok(())
}
