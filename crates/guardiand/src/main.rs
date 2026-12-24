mod config;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use aegis_core::aws::{CredentialsProvider, ImdsCredentials};
use aegis_core::cluster::{Cluster, MachineInfo};
use aegis_core::engine::{FailoverOutcome, GuardSpec, MachineGuard, Prober, TickOutcome};
use aegis_core::fence::{Ec2Fencer, Fencer, LoggingFencer};
use aegis_core::labels::parse_protect_config;
use aegis_core::probe::HttpProber;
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

    match guard.crash(&report.machine_id).await {
        Ok(FailoverOutcome::Replaced(done)) => {
            tracing::info!(
                old = %done.old_machine,
                new = %done.new_machine,
                worker = %done.worker,
                point = %done.point,
                disk_only = done.disk_only,
                attempts = done.attempts,
                "crash failover complete"
            );
            StatusCode::ACCEPTED
        }
        Ok(FailoverOutcome::Skipped) => {
            tracing::info!(machine = %report.machine_id, "crash report skipped by guard");
            StatusCode::ACCEPTED
        }
        Err(err) => {
            tracing::error!(machine = %report.machine_id, error = %err, "crash failover failed");
            StatusCode::INTERNAL_SERVER_ERROR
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

async fn discovery_loop(
    config: Arc<Config>,
    cluster: Arc<dyn Cluster>,
    fencer: Arc<dyn Fencer>,
    prober: Arc<dyn Prober>,
    registry: Registry,
) {
    let interval = Duration::from_secs(config.discover_interval_secs);
    loop {
        discover_once(&config, &cluster, &fencer, &prober, &registry).await;
        tokio::time::sleep(interval).await;
    }
}

async fn discover_once(
    config: &Config,
    cluster: &Arc<dyn Cluster>,
    fencer: &Arc<dyn Fencer>,
    prober: &Arc<dyn Prober>,
    registry: &Registry,
) {
    let machines = match cluster.list_machines(Some(("ha", "true"))).await {
        Ok(machines) => machines,
        Err(err) => {
            tracing::warn!(error = %err, "listing protected machines failed");
            return;
        }
    };

    for machine in machines {
        let protect = parse_protect_config(&machine.labels);
        if !protect.enabled {
            continue;
        }
        if find_guard(registry, &machine.id).await.is_some() {
            continue;
        }
        spawn_guard(
            config,
            cluster.clone(),
            fencer.clone(),
            prober.clone(),
            registry,
            machine,
            protect.interval_secs,
            protect.keep,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_guard(
    config: &Config,
    cluster: Arc<dyn Cluster>,
    fencer: Arc<dyn Fencer>,
    prober: Arc<dyn Prober>,
    registry: &Registry,
    machine: MachineInfo,
    interval_secs: u64,
    keep: usize,
) {
    let spec = GuardSpec {
        machine: machine.id.clone(),
        worker: machine.worker.clone(),
        name: if machine.name.is_empty() {
            machine.id.clone()
        } else {
            machine.name.clone()
        },
        workers: config.workers.clone(),
        networks: config.networks(),
        routes: config.route_specs(),
        labels: machine.labels.clone(),
        keep,
    };
    let guard = Arc::new(MachineGuard::new(spec, cluster, fencer, prober));
    registry.lock().unwrap().push(guard.clone());

    let interval = Duration::from_secs(interval_secs.max(1));
    tracing::info!(
        machine = %machine.id,
        worker = ?machine.worker,
        name = %machine.name,
        interval_secs = interval.as_secs(),
        keep,
        "protecting machine"
    );

    tokio::spawn(async move {
        let mut incident = false;
        let mut healthy_after_incident = 0u32;
        loop {
            match guard.tick().await {
                Ok(TickOutcome::Checkpointed {
                    point,
                    healthy: true,
                }) => {
                    tracing::info!(point = %point, "checkpoint ready and healthy");
                    if incident {
                        healthy_after_incident += 1;
                        if healthy_after_incident >= 3 {
                            guard.mark_stable().await;
                            incident = false;
                            healthy_after_incident = 0;
                            tracing::info!("replacement stable; incident cleared");
                        }
                    }
                }
                Ok(TickOutcome::Checkpointed {
                    point,
                    healthy: false,
                }) => {
                    healthy_after_incident = 0;
                    tracing::warn!(point = %point, "checkpoint taken but app probe failed");
                }
                Ok(TickOutcome::ProbeFailed { consecutive }) => {
                    healthy_after_incident = 0;
                    tracing::warn!(consecutive, "health probe failed");
                }
                Ok(TickOutcome::Failover(FailoverOutcome::Replaced(report))) => {
                    incident = true;
                    healthy_after_incident = 0;
                    tracing::warn!(
                        signal = ?report.signal,
                        old = %report.old_machine,
                        new = %report.new_machine,
                        worker = %report.worker,
                        point = %report.point,
                        disk_only = report.disk_only,
                        attempts = report.attempts,
                        fenced = ?report.fenced_worker,
                        "failover replaced machine"
                    );
                }
                Ok(TickOutcome::Failover(FailoverOutcome::Skipped)) => {
                    tracing::info!("failover signal skipped");
                }
                Err(err) => {
                    healthy_after_incident = 0;
                    tracing::error!(error = %err, "protect tick failed");
                }
            }
            tokio::time::sleep(interval).await;
        }
    });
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
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();

    let args = Args::parse();
    let config = Arc::new(Config::load(&args.config)?);

    let mut vx = VxCluster::with_bin(config.vx_bin.as_str());
    if let Some(api) = &config.virtax_api {
        vx = vx.with_api(api);
    }
    let cluster: Arc<dyn Cluster> = Arc::new(vx);
    let fencer = build_fencer(config.as_ref())?;
    let prober: Arc<dyn Prober> = Arc::new(
        HttpProber::new(config.probe_url.as_str())?
            .with_timeout(Duration::from_millis(config.probe_timeout_ms)),
    );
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

    tokio::spawn(discovery_loop(
        config,
        cluster,
        fencer.clone(),
        prober,
        registry.clone(),
    ));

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
    axum::serve(listener, app).await?;
    Ok(())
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
            headers.insert(
                "x-aegis-admin-token",
                HeaderValue::from_str(token).unwrap(),
            );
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
