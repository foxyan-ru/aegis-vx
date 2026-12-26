mod config;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aegis_core::aws::{CredentialsProvider, ImdsCredentials};
use aegis_core::cluster::Cluster;
use aegis_core::engine::{FailoverOutcome, GuardSpec, MachineGuard, Prober, TickOutcome};
use aegis_core::fence::{Ec2Fencer, Fencer, LoggingFencer};
use aegis_core::labels::parse_protect_config;
use aegis_core::probe::{HttpProber, TunnelProber};
use aegis_core::protocol::CrashReport;
use aegis_core::vx::VxCluster;
use anyhow::Result;
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::config::Config;

type Registry = Arc<Mutex<Vec<Arc<MachineGuard>>>>;

#[derive(Parser, Debug)]
#[command(name = "guardiand", version, about = "Aegis-VX HA control daemon")]
struct Args {
    /// Private, persistent local directory dedicated to this single workload.
    #[arg(long, env = "AEGIS_STATE_DIR")]
    state_dir: PathBuf,

    /// Path to the Aegis-VX daemon config (aegis.toml, not virtax cluster.toml)
    #[arg(long, env = "AEGIS_CONFIG")]
    config: PathBuf,

    /// Listen address for the authenticated crash webhook from trigger services
    #[arg(long, default_value = "0.0.0.0:9090")]
    bind: String,

    /// Shared token expected in the x-aegis-token header
    #[arg(long, env = "AEGIS_TRIGGER_TOKEN")]
    trigger_token: String,

    /// Operator token for POST /fence/{worker}, sent as x-aegis-admin-token
    #[arg(long, env = "AEGIS_ADMIN_TOKEN")]
    admin_token: Option<String>,
}

#[derive(Clone)]
struct AppState {
    token: String,
    admin_token: Option<String>,
    guards: Registry,
    fencer: Arc<dyn Fencer>,
}

async fn health() -> &'static str {
    "ok"
}

async fn find_guard(registry: &Registry, machine_id: &str) -> Option<Arc<MachineGuard>> {
    let guards = { registry.lock().unwrap().clone() };
    for guard in guards {
        if guard.current_machine().await == machine_id {
            return Some(guard);
        }
    }
    None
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

    let Some(guard) = find_guard(&state.guards, &report.machine_id).await else {
        tracing::warn!(
            machine = %report.machine_id,
            "crash report for an unprotected or already replaced machine"
        );
        return StatusCode::NOT_FOUND;
    };

    match guard.accept_crash(&report).await {
        Ok(()) => StatusCode::ACCEPTED,
        Err(err) => {
            tracing::error!(error=%err,"crash evidence unavailable");
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

async fn fence_handler(
    State(state): State<AppState>,
    Path(worker): Path<String>,
    headers: HeaderMap,
) -> StatusCode {
    let Some(expected) = state.admin_token.as_deref() else {
        tracing::warn!("fence request refused: admin token is not configured");
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let supplied = headers
        .get("x-aegis-admin-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    if supplied != expected {
        tracing::warn!(worker = %worker, "fence request refused: invalid admin token");
        return StatusCode::UNAUTHORIZED;
    }
    tracing::warn!(worker = %worker, "fencing worker on operator request");
    match state.fencer.fence(&worker).await {
        Ok(()) => {
            tracing::info!(worker = %worker, "worker fenced");
            StatusCode::ACCEPTED
        }
        Err(err) => {
            tracing::error!(worker = %worker, error = %err, "fencing worker failed");
            StatusCode::INTERNAL_SERVER_ERROR
        }
    }
}

async fn discover(
    config: &Config,
    cluster: &dyn Cluster,
    dir: &std::path::Path,
) -> Result<GuardSpec> {
    if let Some(spec) = MachineGuard::saved_spec(dir)? {
        anyhow::ensure!(
            config.workers == spec.workers
                && config.networks() == spec.networks
                && config.route_specs() == spec.routes,
            "journal configuration changed"
        );
        return Ok(spec);
    }
    loop {
        let machines = cluster.list_machines(Some(("ha", "true"))).await?;
        match machines.as_slice() {
            [] => tokio::time::sleep(Duration::from_secs(config.discover_interval_secs)).await,
            [m] => {
                let protect = parse_protect_config(&m.labels);
                anyhow::ensure!(
                    protect.enabled
                        && m.phase == "running"
                        && m.worker
                            .as_ref()
                            .is_some_and(|w| config.workers.contains(w)),
                    "expected a running protected workload on a configured worker"
                );
                let route = &config.routes[0];
                anyhow::ensure!(
                    cluster.route_target(&route.port).await?
                        == format!("{}:{}:{}", m.id, route.device, route.guest_port),
                    "initial route mismatch"
                );
                return Ok(GuardSpec {
                    machine: m.id.clone(),
                    worker: m.worker.clone(),
                    name: if m.name.is_empty() {
                        m.id.clone()
                    } else {
                        m.name.clone()
                    },
                    workers: config.workers.clone(),
                    networks: config.networks(),
                    routes: config.route_specs(),
                    labels: m.labels.clone(),
                    keep: protect.keep,
                });
            }
            _ => anyhow::bail!("one route requires exactly one protected workload"),
        }
    }
}

async fn control_loop(
    config: Arc<Config>,
    cluster: Arc<dyn Cluster>,
    fencer: Arc<dyn Fencer>,
    prober: Arc<dyn Prober>,
    registry: Registry,
    dir: PathBuf,
) -> Result<()> {
    let spec = discover(&config, cluster.as_ref(), &dir).await?;
    let interval = Duration::from_secs(parse_protect_config(&spec.labels).interval_secs);
    let guard = Arc::new(MachineGuard::new(spec, cluster, fencer, prober).durable(&dir)?);
    registry.lock().unwrap().push(guard.clone());
    loop {
        match guard.tick().await {
            Ok(TickOutcome::Failover(FailoverOutcome::Replaced(report))) => {
                tracing::warn!(?report, "promotion verified")
            }
            Ok(outcome) => tracing::info!(?outcome, "control tick"),
            Err(err) => tracing::error!(error=%err,"control tick failed"),
        }
        guard.wait_for_work(interval).await;
    }
}

fn build_fencer(config: &Config) -> Result<Arc<dyn Fencer>> {
    let Some(region) = &config.ec2_region else {
        tracing::warn!(
            "ec2_region is not configured; dead-worker fencing will fail closed and refuse failover"
        );
        return Ok(Arc::new(LoggingFencer));
    };
    let credentials: Arc<dyn CredentialsProvider> = Arc::new(ImdsCredentials::new()?);
    let fencer = Ec2Fencer::new(
        region.as_str(),
        config.worker_instances.clone(),
        credentials,
    )?;
    tracing::info!(
        region = %region,
        workers = ?config.worker_instances.keys().collect::<Vec<_>>(),
        "dead-worker fencing via EC2 StopInstances (IMDSv2 credentials)"
    );
    Ok(Arc::new(fencer))
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let config = Arc::new(Config::load(&args.config)?);

    let mut vx = VxCluster::with_bin(config.vx_bin.as_str());
    if let Some(api) = &config.virtax_api {
        vx = vx.with_api(api);
    }
    let cluster: Arc<dyn Cluster> = Arc::new(vx);
    let fencer = build_fencer(config.as_ref())?;
    anyhow::ensure!(!args.trigger_token.trim().is_empty(), "empty trigger token");
    anyhow::ensure!(
        config.routes.len() == 1
            && config
                .networks()
                .iter()
                .any(|(nic, _)| *nic == config.routes[0].device),
        "configure one route with an attached network"
    );
    let prober: Arc<dyn Prober> = Arc::new(TunnelProber {
        ingress: HttpProber::new(config.probe_url.as_str())?
            .with_timeout(Duration::from_millis(config.probe_timeout_ms)),
        bin: config.vx_bin.clone(),
        api: config.virtax_api.clone(),
        port: config.routes[0].guest_port,
    });
    let registry: Registry = Arc::new(Mutex::new(Vec::new()));
    let admin_token = args
        .admin_token
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty());

    tracing::info!(
        bind = %args.bind,
        probe_url = %config.probe_url,
        workers = ?config.workers,
        fence_enabled = admin_token.is_some(),
        "guardiand starting"
    );

    let controller = control_loop(
        config,
        cluster,
        fencer.clone(),
        prober,
        registry.clone(),
        args.state_dir,
    );

    let state = AppState {
        token: args.trigger_token,
        admin_token,
        guards: registry,
        fencer,
    };
    let app = Router::new()
        .route("/health", get(health))
        .route("/crash", post(crash_handler))
        .route("/fence/{worker}", post(fence_handler))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&args.bind).await?;
    let addr = listener.local_addr()?;
    tracing::info!(%addr, "crash webhook listening");
    tokio::select! {
        result=controller=>result,
        result=axum::serve(listener,app)=>Ok(result?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use async_trait::async_trait;
    use axum::http::HeaderValue;

    struct FakeFencer {
        calls: Arc<Mutex<Vec<String>>>,
        fail: bool,
    }

    #[async_trait]
    impl Fencer for FakeFencer {
        async fn fence(&self, worker: &str) -> Result<()> {
            self.calls.lock().unwrap().push(worker.to_string());
            if self.fail {
                anyhow::bail!("ec2 stop failed");
            }
            Ok(())
        }
    }

    fn state(admin_token: Option<&str>, fencer: Arc<dyn Fencer>) -> AppState {
        AppState {
            token: "crash-secret".to_string(),
            admin_token: admin_token.map(str::to_string),
            guards: Arc::new(Mutex::new(Vec::new())),
            fencer,
        }
    }

    fn admin_headers(token: Option<&str>) -> HeaderMap {
        let mut headers = HeaderMap::new();
        if let Some(token) = token {
            headers.insert("x-aegis-admin-token", HeaderValue::from_str(token).unwrap());
        }
        headers
    }

    #[tokio::test]
    async fn fences_a_worker_with_the_admin_token() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fencer: Arc<dyn Fencer> = Arc::new(FakeFencer {
            calls: calls.clone(),
            fail: false,
        });

        let status = fence_handler(
            State(state(Some("admin-secret"), fencer)),
            Path("worker-1".to_string()),
            admin_headers(Some("admin-secret")),
        )
        .await;

        assert_eq!(status, StatusCode::ACCEPTED);
        assert_eq!(*calls.lock().unwrap(), vec!["worker-1".to_string()]);
    }

    #[tokio::test]
    async fn rejects_fence_requests_without_a_valid_admin_token() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fencer: Arc<dyn Fencer> = Arc::new(FakeFencer {
            calls: calls.clone(),
            fail: false,
        });

        let missing = fence_handler(
            State(state(Some("admin-secret"), fencer.clone())),
            Path("worker-0".to_string()),
            admin_headers(None),
        )
        .await;
        assert_eq!(missing, StatusCode::UNAUTHORIZED);

        let wrong = fence_handler(
            State(state(Some("admin-secret"), fencer.clone())),
            Path("worker-0".to_string()),
            admin_headers(Some("wrong-secret")),
        )
        .await;
        assert_eq!(wrong, StatusCode::UNAUTHORIZED);

        let disabled = fence_handler(
            State(state(None, fencer)),
            Path("worker-0".to_string()),
            admin_headers(Some("admin-secret")),
        )
        .await;
        assert_eq!(disabled, StatusCode::SERVICE_UNAVAILABLE);
        assert!(calls.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn reports_fencer_failures() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fencer: Arc<dyn Fencer> = Arc::new(FakeFencer {
            calls: calls.clone(),
            fail: true,
        });

        let status = fence_handler(
            State(state(Some("admin-secret"), fencer)),
            Path("worker-0".to_string()),
            admin_headers(Some("admin-secret")),
        )
        .await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(*calls.lock().unwrap(), vec!["worker-0".to_string()]);
    }

    #[tokio::test]
    async fn refuses_to_fence_without_ec2_fencing() {
        let fencer: Arc<dyn Fencer> = Arc::new(LoggingFencer);
        let status = fence_handler(
            State(state(Some("admin-secret"), fencer)),
            Path("worker-0".to_string()),
            admin_headers(Some("admin-secret")),
        )
        .await;

        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    }
}
