use std::sync::{Arc, Mutex};

use axum::{
    extract::State,
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use serde_json::{json, Value};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "demo-app",
    version,
    about = "Aegis-VX demo app: stateful in-memory counter"
)]
struct Args {
    #[arg(long, env = "AEGIS_DEMO_BIND", default_value = "0.0.0.0:8080")]
    bind: String,
}

#[derive(Clone)]
struct AppState {
    counter: Arc<Mutex<u64>>,
}

async fn health() -> &'static str {
    "ok"
}

async fn get_state(State(app): State<AppState>) -> Json<Value> {
    let counter = *app.counter.lock().unwrap();
    Json(json!({ "counter": counter }))
}

async fn increment(State(app): State<AppState>) -> Json<Value> {
    let mut counter = app.counter.lock().unwrap();
    *counter += 1;
    Json(json!({ "counter": *counter }))
}

async fn simulate_crash() -> &'static str {
    tracing::error!("simulate-crash called: aborting process (SIGABRT)");
    std::process::abort();
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let state = AppState {
        counter: Arc::new(Mutex::new(0)),
    };
    let app = Router::new()
        .route("/health", get(health))
        .route("/state", get(get_state))
        .route("/increment", post(increment))
        .route("/simulate-crash", post(simulate_crash))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    tracing::info!(bind = %args.bind, "demo-app listening");
    axum::serve(listener, app).await?;
    Ok(())
}
