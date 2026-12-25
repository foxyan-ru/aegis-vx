mod catcher;

use aegis_core::protocol::EventRecord;
use axum::{routing::get, Json, Router};
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "aegis-agent",
    version,
    about = "Aegis-VX in-machine agent: crash catcher and event recorder"
)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    Catch {
        pid: u32,
        signal: i32,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        exe: Vec<String>,
    },
}

async fn health() -> &'static str {
    "ok"
}

async fn events() -> Json<Vec<EventRecord>> {
    Json(Vec::new())
}

async fn run_agent() -> anyhow::Result<()> {
    let bind = std::env::var("AEGIS_AGENT_BIND").unwrap_or_else(|_| "0.0.0.0:9100".to_string());
    let app = Router::new()
        .route("/health", get(health))
        .route("/events", get(events));

    let listener = tokio::net::TcpListener::bind(&bind).await?;
    tracing::info!(%bind, "aegis-agent listening (recorder scaffold; aya eBPF lands after Gate 5)");
    axum::serve(listener, app).await?;
    Ok(())
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    match Cli::parse().command {
        Some(Command::Catch { pid, signal, exe }) => {
            let exe = if exe.is_empty() {
                "unknown".to_string()
            } else {
                exe.join(" ")
            };
            catcher::run_catch(pid, signal, exe).await
        }
        None => run_agent().await,
    }
}
