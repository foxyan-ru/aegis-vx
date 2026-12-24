use aegis_core::protocol::TriggerRequest;
use axum::{
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "trigger", version, about = "Aegis-VX trigger host service")]
struct Args {
    /// Listen address on the worker host
    #[arg(long, default_value = "10.64.255.200:7000")]
    bind: String,

    /// guardiand crash webhook URL (forwarding is wired on day 29)
    #[arg(long, env = "AEGIS_GUARD_URL")]
    guardiand_url: Option<String>,

    /// Shared token for guardiand
    #[arg(long, env = "AEGIS_TRIGGER_TOKEN")]
    token: Option<String>,
}

async fn health() -> &'static str {
    "ok"
}

async fn report(Json(request): Json<TriggerRequest>) -> StatusCode {
    tracing::warn!(
        signal = request.signal,
        pid = request.pid,
        exe = %request.exe,
        events = request.events.len(),
        "crash report from machine (WhoIs lookup + forward to guardiand TODO)"
    );
    StatusCode::ACCEPTED
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let args = Args::parse();
    tracing::info!(
        bind = %args.bind,
        forward_to = ?args.guardiand_url,
        token_set = args.token.is_some(),
        "trigger starting"
    );

    let app = Router::new()
        .route("/health", get(health))
        .route("/report", post(report));

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
