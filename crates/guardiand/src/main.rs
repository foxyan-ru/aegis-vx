use aegis_core::protocol::CrashReport;
use axum::{
    extract::State,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use clap::Parser;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "guardiand", version, about = "Aegis-VX HA control daemon")]
struct Args {
    /// Path to the virtax cluster.toml describing the cluster
    #[arg(long, env = "AEGIS_CLUSTER_CONFIG")]
    cluster_config: Option<String>,

    /// Listen address for the authenticated crash webhook from trigger services
    #[arg(long, default_value = "0.0.0.0:9090")]
    bind: String,

    /// Shared token expected in the x-aegis-token header
    #[arg(long, env = "AEGIS_TRIGGER_TOKEN")]
    trigger_token: String,
}

#[derive(Clone)]
struct AppState {
    token: String,
}

async fn crash_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(report): Json<CrashReport>,
) -> StatusCode {
    let supplied = headers
        .get("x-aegis-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if supplied != state.token.as_str() {
        return StatusCode::UNAUTHORIZED;
    }

    tracing::warn!(
        machine = %report.machine_id,
        signal = report.signal,
        pid = report.pid,
        exe = %report.exe,
        events = report.events.len(),
        "crash report received"
    );
    // TODO(day 29): capture a forensic point, wait until it is ready, then answer.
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
        cluster_config = ?args.cluster_config,
        "guardiand starting"
    );

    let state = AppState {
        token: args.trigger_token,
    };
    let app = Router::new()
        .route("/crash", post(crash_handler))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    let addr = listener.local_addr()?;
    tracing::info!(%addr, "crash webhook listening");
    axum::serve(listener, app).await?;
    Ok(())
}
