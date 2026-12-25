mod whois;

use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use aegis_core::protocol::{CrashReport, TriggerRequest, WhoIsResponse};
use anyhow::{Context, Result};
use axum::{
    extract::{ConnectInfo, State},
    http::StatusCode,
    routing::{get, post},
    Json, Router,
};
use clap::Parser;
use tracing_subscriber::EnvFilter;

use crate::whois::{GrpcWhoIs, WhoIsLookup};

const DEFAULT_LISTEN: &str = "10.64.255.200";
const DEFAULT_PORT: u16 = 7000;
const DEFAULT_FORWARD_TIMEOUT_SECS: u64 = 180;

#[derive(Parser, Debug)]
#[command(name = "trigger", version, about = "Aegis-VX trigger host service")]
struct Args {
    /// Full listen address override for local testing (host:port)
    #[arg(long)]
    bind: Option<String>,

    /// Address the worker passes with --listen=<address> (an IP without port)
    #[arg(long)]
    listen: Option<String>,

    /// TCP port to listen on at --listen (or the default address)
    #[arg(long, default_value_t = DEFAULT_PORT)]
    port: u16,

    /// Path the worker passes with --config=<path> (JSON; accepted for the host-service contract)
    #[arg(long)]
    config: Option<std::path::PathBuf>,

    /// Worker socket path passed with --worker=<path>, used for the WhoIs gRPC call
    #[arg(long)]
    worker: Option<std::path::PathBuf>,

    /// guardiand base URL, e.g. http://10.64.255.200:9090
    #[arg(long, env = "AEGIS_GUARD_URL")]
    guardiand_url: Option<String>,

    /// Shared token for guardiand, sent as x-aegis-token
    #[arg(long, env = "AEGIS_TRIGGER_TOKEN")]
    token: Option<String>,

    /// Seconds to wait for guardiand to save the crash point and answer
    #[arg(long, default_value_t = DEFAULT_FORWARD_TIMEOUT_SECS)]
    forward_timeout_secs: u64,
}

#[derive(Clone)]
struct AppState {
    who_is: Option<Arc<dyn WhoIsLookup>>,
    guardiand_url: Option<String>,
    token: Option<String>,
    client: reqwest::Client,
}

async fn health() -> &'static str {
    "ok"
}

fn listen_address(bind: Option<&str>, listen: Option<&str>, port: u16) -> String {
    if let Some(bind) = bind.map(str::trim).filter(|bind| !bind.is_empty()) {
        return bind.to_string();
    }
    let host = listen
        .map(str::trim)
        .filter(|listen| !listen.is_empty())
        .unwrap_or(DEFAULT_LISTEN);
    match host.parse::<IpAddr>() {
        Ok(ip) => SocketAddr::new(ip, port).to_string(),
        Err(_) => format!("{host}:{port}"),
    }
}

fn caller_address(ip: IpAddr) -> String {
    match ip {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.to_string(),
            None => v6.to_string(),
        },
    }
}

fn crash_url(base: &str) -> String {
    let trimmed = base.trim().trim_end_matches('/');
    if trimmed.ends_with("/crash") {
        trimmed.to_string()
    } else {
        format!("{trimmed}/crash")
    }
}

fn read_config(path: Option<&Path>) -> Result<bool> {
    let Some(path) = path else {
        return Ok(false);
    };
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("reading --config {}", path.display()))?;
    let _: serde_json::Value = serde_json::from_str(&text)
        .with_context(|| format!("parsing --config {} as JSON", path.display()))?;
    Ok(true)
}

async fn whois_handler(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Result<Json<WhoIsResponse>, StatusCode> {
    let caller = caller_address(peer.ip());
    let Some(who_is) = &state.who_is else {
        tracing::error!(
            caller = %caller,
            "rejecting WhoIs lookup: --worker socket is not configured"
        );
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    };
    match who_is.machine_for(&caller).await {
        Ok(Some(machine_id)) => Ok(Json(WhoIsResponse { machine_id })),
        Ok(None) => {
            tracing::warn!(
                caller = %caller,
                "WhoIs lookup rejected: caller is not a machine on this worker"
            );
            Err(StatusCode::NOT_FOUND)
        }
        Err(error) => {
            tracing::error!(
                caller = %caller,
                error = %error,
                "WhoIs lookup failed"
            );
            Err(StatusCode::SERVICE_UNAVAILABLE)
        }
    }
}

async fn report(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(request): Json<TriggerRequest>,
) -> StatusCode {
    let caller = caller_address(peer.ip());

    let Some(who_is) = &state.who_is else {
        tracing::error!(
            caller = %caller,
            "rejecting crash report: --worker socket is not configured"
        );
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let (Some(base_url), Some(token)) = (&state.guardiand_url, &state.token) else {
        tracing::error!(
            caller = %caller,
            "rejecting crash report: guardiand URL or shared token is not configured"
        );
        return StatusCode::SERVICE_UNAVAILABLE;
    };

    let machine_id = match who_is.machine_for(&caller).await {
        Ok(Some(machine_id)) => machine_id,
        Ok(None) => {
            tracing::warn!(
                caller = %caller,
                pid = request.pid,
                "rejecting crash report: caller is not a machine on this worker"
            );
            return StatusCode::NOT_FOUND;
        }
        Err(error) => {
            tracing::error!(
                caller = %caller,
                error = %error,
                "rejecting crash report: WhoIs lookup failed"
            );
            return StatusCode::SERVICE_UNAVAILABLE;
        }
    };

    let crash = CrashReport {
        machine_id: machine_id.clone(),
        signal: request.signal,
        pid: request.pid,
        exe: request.exe,
        timestamp_unix: request.timestamp_unix,
        events: request.events,
    };
    let url = crash_url(base_url);
    tracing::warn!(
        machine = %machine_id,
        caller = %caller,
        signal = crash.signal,
        pid = crash.pid,
        exe = %crash.exe,
        events = crash.events.len(),
        "forwarding crash report to guardiand"
    );

    let response = state
        .client
        .post(url.as_str())
        .header("x-aegis-token", token.as_str())
        .json(&crash)
        .send()
        .await;
    match response {
        Ok(response) if response.status() == StatusCode::ACCEPTED => {
            tracing::info!(machine = %machine_id, "guardiand accepted crash report");
            StatusCode::ACCEPTED
        }
        Ok(response) => {
            let status = response.status();
            tracing::error!(
                machine = %machine_id,
                %status,
                "guardiand refused crash report"
            );
            StatusCode::BAD_GATEWAY
        }
        Err(error) if error.is_timeout() => {
            tracing::error!(
                machine = %machine_id,
                error = %error,
                "guardiand crash report timed out"
            );
            StatusCode::GATEWAY_TIMEOUT
        }
        Err(error) => {
            tracing::error!(
                machine = %machine_id,
                error = %error,
                "forwarding crash report to guardiand failed"
            );
            StatusCode::BAD_GATEWAY
        }
    }
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/whois", get(whois_handler))
        .route("/report", post(report))
        .with_state(state)
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let args = Args::parse();
    let bind = listen_address(args.bind.as_deref(), args.listen.as_deref(), args.port);
    let config_present = read_config(args.config.as_deref())?;
    let who_is: Option<Arc<dyn WhoIsLookup>> = match args.worker.as_deref() {
        Some(path) => Some(Arc::new(GrpcWhoIs::connect(path)?) as Arc<dyn WhoIsLookup>),
        None => None,
    };
    let guardiand_url = args
        .guardiand_url
        .map(|url| url.trim().trim_end_matches('/').to_string())
        .filter(|url| !url.is_empty());
    let token = args.token.filter(|token| !token.trim().is_empty());
    let forward_timeout_secs = args.forward_timeout_secs.max(1);

    if who_is.is_none() {
        tracing::warn!("--worker is not set; /report will refuse with 503");
    }
    if guardiand_url.is_none() {
        tracing::warn!(
            "AEGIS_GUARD_URL / --guardiand-url is not set; /report will refuse with 503"
        );
    }
    if token.is_none() {
        tracing::warn!("AEGIS_TRIGGER_TOKEN / --token is not set; /report will refuse with 503");
    }

    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(forward_timeout_secs))
        .build()
        .context("building the guardiand HTTP client")?;

    tracing::info!(
        bind = %bind,
        worker = ?args.worker,
        guardiand_url = ?guardiand_url,
        token_set = token.is_some(),
        config_present,
        forward_timeout_secs,
        "trigger starting"
    );

    let state = AppState {
        who_is,
        guardiand_url,
        token,
        client,
    };
    let app = router(state);
    let listener = tokio::net::TcpListener::bind(&bind)
        .await
        .with_context(|| format!("binding trigger listener on {bind}"))?;
    let addr = listener.local_addr()?;
    tracing::info!(addr = %addr, "trigger host service listening");
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use aegis_core::protocol::{EventRecord, WhoIsResponse};
    use axum::http::HeaderMap;
    use tokio::net::TcpListener;

    type Received = Arc<Mutex<Vec<(Option<String>, CrashReport)>>>;

    struct FakeWhoIs {
        answer: std::result::Result<Option<String>, String>,
        seen: Arc<Mutex<Vec<String>>>,
    }

    #[async_trait::async_trait]
    impl WhoIsLookup for FakeWhoIs {
        async fn machine_for(&self, address: &str) -> std::result::Result<Option<String>, String> {
            self.seen.lock().unwrap().push(address.to_string());
            self.answer.clone()
        }
    }

    #[derive(Clone)]
    struct GuardMock {
        status: StatusCode,
        received: Received,
    }

    async fn guard_crash(
        State(state): State<GuardMock>,
        headers: HeaderMap,
        Json(report): Json<CrashReport>,
    ) -> StatusCode {
        let token = headers
            .get("x-aegis-token")
            .and_then(|value| value.to_str().ok())
            .map(str::to_string);
        state.received.lock().unwrap().push((token, report));
        state.status
    }

    async fn spawn_guard_mock(status: StatusCode) -> (String, Received) {
        let received: Received = Arc::new(Mutex::new(Vec::new()));
        let state = GuardMock {
            status,
            received: received.clone(),
        };
        let app = Router::new()
            .route("/crash", post(guard_crash))
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        (format!("http://{addr}"), received)
    }

    async fn spawn_trigger(state: AppState) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(
                listener,
                router(state).into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        format!("http://{addr}")
    }

    fn test_client() -> reqwest::Client {
        reqwest::Client::builder().no_proxy().build().unwrap()
    }

    fn test_state(
        who_is: Option<Arc<dyn WhoIsLookup>>,
        guardiand_url: Option<String>,
        token: Option<&str>,
    ) -> AppState {
        AppState {
            who_is,
            guardiand_url,
            token: token.map(str::to_string),
            client: test_client(),
        }
    }

    fn sample_request() -> TriggerRequest {
        TriggerRequest {
            signal: 6,
            pid: 42,
            exe: "demo-app".to_string(),
            timestamp_unix: 1_700_000_000,
            events: vec![EventRecord {
                kind: "signal".to_string(),
                detail: "SIGABRT".to_string(),
                timestamp_ns: 123,
            }],
        }
    }

    fn fake_who_is(
        answer: std::result::Result<Option<String>, String>,
    ) -> (Arc<dyn WhoIsLookup>, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let who_is: Arc<dyn WhoIsLookup> = Arc::new(FakeWhoIs {
            answer,
            seen: seen.clone(),
        });
        (who_is, seen)
    }

    #[test]
    fn resolves_the_worker_supplied_listen_address() {
        assert_eq!(listen_address(None, None, 7000), "10.64.255.200:7000");
        assert_eq!(
            listen_address(None, Some("10.64.0.5"), 7000),
            "10.64.0.5:7000"
        );
        assert_eq!(
            listen_address(Some("127.0.0.1:9999"), Some("10.64.0.5"), 7000),
            "127.0.0.1:9999"
        );
    }

    #[test]
    fn normalizes_ipv4_mapped_caller_addresses() {
        assert_eq!(
            caller_address("::ffff:10.64.0.2".parse().unwrap()),
            "10.64.0.2"
        );
        assert_eq!(caller_address("10.64.0.2".parse().unwrap()), "10.64.0.2");
        assert_eq!(caller_address("fd00::1".parse().unwrap()), "fd00::1");
    }

    #[test]
    fn builds_the_crash_webhook_url() {
        assert_eq!(
            crash_url("http://10.64.255.200:9090"),
            "http://10.64.255.200:9090/crash"
        );
        assert_eq!(
            crash_url("http://10.64.255.200:9090/"),
            "http://10.64.255.200:9090/crash"
        );
        assert_eq!(
            crash_url("http://10.64.255.200:9090/crash"),
            "http://10.64.255.200:9090/crash"
        );
    }

    #[tokio::test]
    async fn tells_the_caller_which_machine_it_is() {
        let (who_is, seen) = fake_who_is(Ok(Some("mch_test".to_string())));
        let trigger_url = spawn_trigger(test_state(Some(who_is), None, None)).await;

        let response = test_client()
            .get(format!("{trigger_url}/whois"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body: WhoIsResponse = response.json().await.unwrap();
        assert_eq!(body.machine_id, "mch_test");
        assert_eq!(*seen.lock().unwrap(), vec!["127.0.0.1".to_string()]);
    }

    #[tokio::test]
    async fn whois_reports_unknown_callers_and_unavailable_workers() {
        let (who_is, _) = fake_who_is(Ok(None));
        let unknown_trigger = spawn_trigger(test_state(Some(who_is), None, None)).await;
        let response = test_client()
            .get(format!("{unknown_trigger}/whois"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);

        let (who_is, _) = fake_who_is(Err("worker socket unavailable".to_string()));
        let failing_trigger = spawn_trigger(test_state(Some(who_is), None, None)).await;
        let response = test_client()
            .get(format!("{failing_trigger}/whois"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

        let missing_trigger = spawn_trigger(test_state(None, None, None)).await;
        let response = test_client()
            .get(format!("{missing_trigger}/whois"))
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn forwards_a_known_machine_report_to_guardiand() {
        let (guard_url, received) = spawn_guard_mock(StatusCode::ACCEPTED).await;
        let (who_is, seen) = fake_who_is(Ok(Some("mch_test".to_string())));
        let trigger_url = spawn_trigger(test_state(
            Some(who_is),
            Some(guard_url),
            Some("shared-secret"),
        ))
        .await;

        let response = test_client()
            .post(format!("{trigger_url}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::ACCEPTED);

        assert_eq!(*seen.lock().unwrap(), vec!["127.0.0.1".to_string()]);
        let received = received.lock().unwrap();
        assert_eq!(received.len(), 1);
        let (token, report) = &received[0];
        assert_eq!(token.as_deref(), Some("shared-secret"));
        assert_eq!(report.machine_id, "mch_test");
        assert_eq!(report.signal, 6);
        assert_eq!(report.pid, 42);
        assert_eq!(report.exe, "demo-app");
        assert_eq!(report.events.len(), 1);
        assert_eq!(report.events[0].kind, "signal");
    }

    #[tokio::test]
    async fn rejects_a_caller_that_is_not_a_machine_on_this_worker() {
        let (guard_url, received) = spawn_guard_mock(StatusCode::ACCEPTED).await;
        let (who_is, seen) = fake_who_is(Ok(None));
        let trigger_url = spawn_trigger(test_state(
            Some(who_is),
            Some(guard_url),
            Some("shared-secret"),
        ))
        .await;

        let response = test_client()
            .post(format!("{trigger_url}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(*seen.lock().unwrap(), vec!["127.0.0.1".to_string()]);
        assert!(received.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn rejects_a_report_when_whois_fails() {
        let (guard_url, received) = spawn_guard_mock(StatusCode::ACCEPTED).await;
        let (who_is, _) = fake_who_is(Err("worker socket unavailable".to_string()));
        let trigger_url = spawn_trigger(test_state(
            Some(who_is),
            Some(guard_url),
            Some("shared-secret"),
        ))
        .await;

        let response = test_client()
            .post(format!("{trigger_url}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert!(received.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn refuses_reports_when_configuration_is_missing() {
        let without_worker = spawn_trigger(test_state(
            None,
            Some("http://127.0.0.1:1".to_string()),
            Some("shared-secret"),
        ))
        .await;
        let response = test_client()
            .post(format!("{without_worker}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

        let (who_is, _) = fake_who_is(Ok(Some("mch_test".to_string())));
        let without_token = spawn_trigger(test_state(
            Some(who_is),
            Some("http://127.0.0.1:1".to_string()),
            None,
        ))
        .await;
        let response = test_client()
            .post(format!("{without_token}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

        let (who_is, _) = fake_who_is(Ok(Some("mch_test".to_string())));
        let without_guard =
            spawn_trigger(test_state(Some(who_is), None, Some("shared-secret"))).await;
        let response = test_client()
            .post(format!("{without_guard}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    }

    #[tokio::test]
    async fn returns_bad_gateway_when_guardiand_refuses_the_report() {
        let (guard_url, received) = spawn_guard_mock(StatusCode::INTERNAL_SERVER_ERROR).await;
        let (who_is, _) = fake_who_is(Ok(Some("mch_test".to_string())));
        let trigger_url = spawn_trigger(test_state(
            Some(who_is),
            Some(guard_url),
            Some("shared-secret"),
        ))
        .await;

        let response = test_client()
            .post(format!("{trigger_url}/report"))
            .json(&sample_request())
            .send()
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::BAD_GATEWAY);
        assert_eq!(received.lock().unwrap().len(), 1);
    }
}
