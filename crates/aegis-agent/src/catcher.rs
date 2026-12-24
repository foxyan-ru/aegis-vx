use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use aegis_core::protocol::{EventRecord, TriggerRequest, WhoIsResponse};
use anyhow::{Context, Result};
use tokio::io::{AsyncRead, AsyncWriteExt};

const DEFAULT_TRIGGER_URL: &str = "http://10.64.255.200:7000";
const DEFAULT_EVENTS_URL: &str = "http://127.0.0.1:9100/events";
const DEFAULT_CRASH_DIR: &str = "/var/crash";
const DEFAULT_REPORT_TIMEOUT_SECS: u64 = 200;
const DEFAULT_WHOIS_TIMEOUT_SECS: u64 = 10;
const DEFAULT_WHOIS_POLL_SECS: u64 = 3;
const EVENTS_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone)]
struct CatcherConfig {
    trigger_url: String,
    events_url: String,
    crash_dir: PathBuf,
    report_timeout: Duration,
    whois_timeout: Duration,
    poll_interval: Duration,
}

#[derive(Debug, PartialEq, Eq)]
enum CatcherOutcome {
    Reported {
        machine_id: String,
    },
    Copied {
        machine_id: String,
        core: PathBuf,
    },
    CoreFallback {
        core: PathBuf,
    },
}

fn env_or(name: &str, default: &str) -> String {
    std::env::var(name)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| default.to_string())
}

fn env_secs(name: &str, default_secs: u64) -> Result<Duration> {
    let raw = env_or(name, &default_secs.to_string());
    let secs: u64 = raw
        .parse()
        .with_context(|| format!("parsing {name} as whole seconds"))?;
    Ok(Duration::from_secs(secs.max(1)))
}

impl CatcherConfig {
    fn from_env() -> Result<Self> {
        let trigger_url = env_or("AEGIS_TRIGGER_URL", DEFAULT_TRIGGER_URL)
            .trim_end_matches('/')
            .to_string();
        Ok(Self {
            trigger_url,
            events_url: env_or("AEGIS_EVENTS_URL", DEFAULT_EVENTS_URL),
            crash_dir: PathBuf::from(env_or("AEGIS_CRASH_DIR", DEFAULT_CRASH_DIR)),
            report_timeout: env_secs("AEGIS_REPORT_TIMEOUT_SECS", DEFAULT_REPORT_TIMEOUT_SECS)?,
            whois_timeout: env_secs("AEGIS_WHOIS_TIMEOUT_SECS", DEFAULT_WHOIS_TIMEOUT_SECS)?,
            poll_interval: env_secs("AEGIS_WHOIS_POLL_SECS", DEFAULT_WHOIS_POLL_SECS)?,
        })
    }
}

pub(crate) async fn run_catch(pid: u32, signal: i32, exe: String) -> Result<()> {
    let config = CatcherConfig::from_env()?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .connect_timeout(Duration::from_secs(3))
        .pool_max_idle_per_host(0)
        .build()
        .context("building the crash catcher HTTP client")?;
    let mut input = tokio::io::stdin();
    let outcome = catch_crash(&client, &config, pid, signal, exe, &mut input).await?;
    match outcome {
        CatcherOutcome::Reported { machine_id } => {
            tracing::info!(%machine_id, "crash catcher exiting after guardiand accepted the report");
        }
        CatcherOutcome::Copied { machine_id, core } => {
            tracing::warn!(
                %machine_id,
                core = %core.display(),
                "crash catcher saved a core in a copied machine"
            );
        }
        CatcherOutcome::CoreFallback { core } => {
            tracing::warn!(core = %core.display(), "crash catcher saved a core without guardiand");
        }
    }
    Ok(())
}

fn endpoint(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim().trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

async fn who_am_i(
    client: &reqwest::Client,
    trigger_url: &str,
    timeout: Duration,
) -> std::result::Result<String, String> {
    let response = client
        .get(endpoint(trigger_url, "whois"))
        .timeout(timeout)
        .send()
        .await
        .map_err(|error| format!("WhoIs request failed: {error}"))?;
    let status = response.status();
    if status != reqwest::StatusCode::OK {
        return Err(format!("WhoIs returned HTTP {status}"));
    }
    let body = response
        .json::<WhoIsResponse>()
        .await
        .map_err(|error| format!("decoding the WhoIs response failed: {error}"))?;
    if body.machine_id.trim().is_empty() {
        return Err("WhoIs returned an empty machine id".to_string());
    }
    Ok(body.machine_id)
}

async fn fetch_events(client: &reqwest::Client, events_url: &str) -> Vec<EventRecord> {
    let response = match client.get(events_url).timeout(EVENTS_TIMEOUT).send().await {
        Ok(response) if response.status().is_success() => response,
        Ok(response) => {
            tracing::warn!(
                status = %response.status(),
                "event recorder returned an error; reporting without events"
            );
            return Vec::new();
        }
        Err(error) => {
            tracing::warn!(
                error = %error,
                "could not reach the event recorder; reporting without events"
            );
            return Vec::new();
        }
    };
    match response.json::<Vec<EventRecord>>().await {
        Ok(events) => events,
        Err(error) => {
            tracing::warn!(error = %error, "could not decode recorder events");
            Vec::new()
        }
    }
}

async fn send_report(
    client: reqwest::Client,
    url: String,
    request: TriggerRequest,
    timeout: Duration,
) -> std::result::Result<(), String> {
    let response = client
        .post(url)
        .timeout(timeout)
        .json(&request)
        .send()
        .await
        .map_err(|error| format!("posting the crash report failed: {error}"))?;
    let status = response.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(format!("trigger service answered HTTP {status}"))
    }
}

async fn save_core<R: AsyncRead + Unpin>(dir: &Path, input: &mut R) -> Result<PathBuf> {
    tokio::fs::create_dir_all(dir)
        .await
        .with_context(|| format!("creating crash directory {}", dir.display()))?;
    let path = dir.join("core");
    let mut file = tokio::fs::File::create(&path)
        .await
        .with_context(|| format!("creating core file {}", path.display()))?;
    let bytes = tokio::io::copy(input, &mut file)
        .await
        .with_context(|| format!("writing core file {}", path.display()))?;
    file.flush()
        .await
        .with_context(|| format!("flushing core file {}", path.display()))?;
    tracing::info!(path = %path.display(), bytes, "core dump written");
    Ok(path)
}

async fn catch_crash<R: AsyncRead + Unpin>(
    client: &reqwest::Client,
    config: &CatcherConfig,
    pid: u32,
    signal: i32,
    exe: String,
    input: &mut R,
) -> Result<CatcherOutcome> {
    let original_machine = match who_am_i(client, &config.trigger_url, config.whois_timeout).await {
        Ok(machine_id) => machine_id,
        Err(error) => {
            tracing::error!(
                error = %error,
                "could not identify this machine through the trigger service; saving core"
            );
            let core = save_core(&config.crash_dir, input).await?;
            return Ok(CatcherOutcome::CoreFallback { core });
        }
    };

    let events = fetch_events(client, &config.events_url).await;
    let request = TriggerRequest {
        signal,
        pid,
        exe,
        timestamp_unix: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs(),
        events,
    };
    tracing::info!(
        machine = %original_machine,
        pid,
        signal,
        exe = %request.exe,
        events = request.events.len(),
        "reporting crash to the trigger service"
    );

    let report = send_report(
        client.clone(),
        endpoint(&config.trigger_url, "report"),
        request,
        config.report_timeout,
    );
    tokio::pin!(report);

    let mut identity_check =
        tokio::time::interval(config.poll_interval.max(Duration::from_millis(10)));
    identity_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    identity_check.tick().await;

    loop {
        tokio::select! {
            result = &mut report => match result {
                Ok(()) => {
                    tracing::info!(
                        machine = %original_machine,
                        "guardiand accepted the crash report"
                    );
                    return Ok(CatcherOutcome::Reported {
                        machine_id: original_machine,
                    });
                }
                Err(error) => {
                    tracing::warn!(
                        machine = %original_machine,
                        error = %error,
                        "crash report was not accepted; saving core"
                    );
                    match who_am_i(client, &config.trigger_url, config.whois_timeout).await {
                        Ok(current) if current != original_machine => {
                            let core = save_core(&config.crash_dir, input).await?;
                            tracing::warn!(
                                original = %original_machine,
                                current = %current,
                                path = %core.display(),
                                "crash catcher resumed in a copied machine; saved core"
                            );
                            return Ok(CatcherOutcome::Copied {
                                machine_id: current,
                                core,
                            });
                        }
                        _ => {}
                    }
                    let core = save_core(&config.crash_dir, input).await?;
                    return Ok(CatcherOutcome::CoreFallback { core });
                }
            },
            _ = identity_check.tick() => {
                match who_am_i(client, &config.trigger_url, config.whois_timeout).await {
                    Ok(current) if current != original_machine => {
                        let core = save_core(&config.crash_dir, input).await?;
                        tracing::warn!(
                            original = %original_machine,
                            current = %current,
                            path = %core.display(),
                            "crash catcher resumed in a copied machine; saved core"
                        );
                        return Ok(CatcherOutcome::Copied {
                            machine_id: current,
                            core,
                        });
                    }
                    Ok(_) => {}
                    Err(error) => {
                        tracing::debug!(
                            error = %error,
                            "machine identity check failed while waiting for guardiand"
                        );
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}};

    use axum::{
        extract::State,
        http::StatusCode,
        routing::{get, post},
        Json, Router,
    };
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    #[derive(Clone)]
    struct MockTrigger {
        identities: Arc<Mutex<VecDeque<String>>>,
        reports: Arc<Mutex<Vec<TriggerRequest>>>,
        events: Arc<Mutex<Vec<EventRecord>>>,
        report_status: StatusCode,
        hang_report: bool,
    }

    async fn mock_whois(State(state): State<MockTrigger>) -> (StatusCode, Json<WhoIsResponse>) {
        match state.identities.lock().unwrap().pop_front() {
            Some(machine_id) => (
                StatusCode::OK,
                Json(WhoIsResponse { machine_id }),
            ),
            None => (
                StatusCode::NOT_FOUND,
                Json(WhoIsResponse {
                    machine_id: String::new(),
                }),
            ),
        }
    }

    async fn mock_report(
        State(state): State<MockTrigger>,
        Json(request): Json<TriggerRequest>,
    ) -> StatusCode {
        state.reports.lock().unwrap().push(request);
        if state.hang_report {
            std::future::pending::<()>().await;
        }
        state.report_status
    }

    async fn mock_events(State(state): State<MockTrigger>) -> Json<Vec<EventRecord>> {
        Json(state.events.lock().unwrap().clone())
    }

    async fn spawn_mock(state: MockTrigger) -> String {
        let app = Router::new()
            .route("/whois", get(mock_whois))
            .route("/report", post(mock_report))
            .route("/events", get(mock_events))
            .with_state(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        format!("http://{addr}")
    }

    fn test_client() -> reqwest::Client {
        reqwest::Client::builder()
            .no_proxy()
            .pool_max_idle_per_host(0)
            .build()
            .unwrap()
    }

    fn temp_crash_dir(label: &str) -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aegis-catcher-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn test_config(trigger_url: String, crash_dir: PathBuf) -> CatcherConfig {
        CatcherConfig {
            events_url: format!("{trigger_url}/events"),
            trigger_url,
            crash_dir,
            report_timeout: Duration::from_secs(5),
            whois_timeout: Duration::from_millis(500),
            poll_interval: Duration::from_millis(20),
        }
    }

    async fn input_with(bytes: &'static [u8]) -> tokio::io::DuplexStream {
        let (mut writer, reader) = tokio::io::duplex(64);
        writer.write_all(bytes).await.unwrap();
        drop(writer);
        reader
    }

    fn identities(items: &[&str]) -> Arc<Mutex<VecDeque<String>>> {
        Arc::new(Mutex::new(
            items.iter().map(|item| item.to_string()).collect(),
        ))
    }

    #[tokio::test]
    async fn reports_a_crash_to_the_trigger_service() {
        let events = vec![EventRecord {
            kind: "signal".to_string(),
            detail: "SIGABRT".to_string(),
            timestamp_ns: 7,
        }];
        let reports = Arc::new(Mutex::new(Vec::new()));
        let state = MockTrigger {
            identities: identities(&["mch_old"; 8]),
            reports: reports.clone(),
            events: Arc::new(Mutex::new(events.clone())),
            report_status: StatusCode::ACCEPTED,
            hang_report: false,
        };
        let trigger_url = spawn_mock(state).await;
        let crash_dir = temp_crash_dir("reported");
        let config = test_config(trigger_url, crash_dir.clone());
        let mut input = input_with(b"core-should-not-be-read").await;

        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            catch_crash(
                &test_client(),
                &config,
                42,
                6,
                "demo-app".to_string(),
                &mut input,
            ),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            outcome,
            CatcherOutcome::Reported {
                machine_id: "mch_old".to_string()
            }
        );
        let received = reports.lock().unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(received[0].pid, 42);
        assert_eq!(received[0].signal, 6);
        assert_eq!(received[0].exe, "demo-app");
        assert_eq!(received[0].events, events);
        assert!(!crash_dir.join("core").exists());
    }

    #[tokio::test]
    async fn detects_a_copy_and_saves_the_core() {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let state = MockTrigger {
            identities: identities(&["mch_old", "mch_new"]),
            reports: reports.clone(),
            events: Arc::new(Mutex::new(Vec::new())),
            report_status: StatusCode::ACCEPTED,
            hang_report: true,
        };
        let trigger_url = spawn_mock(state).await;
        let crash_dir = temp_crash_dir("copied");
        let mut config = test_config(trigger_url, crash_dir.clone());
        config.poll_interval = Duration::from_millis(10);
        let mut input = input_with(b"elf-core-bytes").await;

        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            catch_crash(
                &test_client(),
                &config,
                99,
                11,
                "demo-app".to_string(),
                &mut input,
            ),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            outcome,
            CatcherOutcome::Copied {
                machine_id: "mch_new".to_string(),
                core: crash_dir.join("core"),
            }
        );
        assert_eq!(
            tokio::fs::read(crash_dir.join("core")).await.unwrap(),
            b"elf-core-bytes".to_vec()
        );
        assert_eq!(reports.lock().unwrap().len(), 1);
        let _ = tokio::fs::remove_dir_all(&crash_dir).await;
    }

    #[tokio::test]
    async fn saves_the_core_when_the_machine_cannot_be_identified() {
        let state = MockTrigger {
            identities: identities(&[]),
            reports: Arc::new(Mutex::new(Vec::new())),
            events: Arc::new(Mutex::new(Vec::new())),
            report_status: StatusCode::ACCEPTED,
            hang_report: false,
        };
        let trigger_url = spawn_mock(state).await;
        let crash_dir = temp_crash_dir("unidentified");
        let config = test_config(trigger_url, crash_dir.clone());
        let mut input = input_with(b"fallback-core").await;

        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            catch_crash(
                &test_client(),
                &config,
                7,
                6,
                "demo-app".to_string(),
                &mut input,
            ),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            outcome,
            CatcherOutcome::CoreFallback {
                core: crash_dir.join("core"),
            }
        );
        assert_eq!(
            tokio::fs::read(crash_dir.join("core")).await.unwrap(),
            b"fallback-core".to_vec()
        );
        let _ = tokio::fs::remove_dir_all(&crash_dir).await;
    }

    #[tokio::test]
    async fn saves_the_core_when_the_trigger_refuses_the_report() {
        let reports = Arc::new(Mutex::new(Vec::new()));
        let state = MockTrigger {
            identities: identities(&["mch_old"; 8]),
            reports: reports.clone(),
            events: Arc::new(Mutex::new(Vec::new())),
            report_status: StatusCode::SERVICE_UNAVAILABLE,
            hang_report: false,
        };
        let trigger_url = spawn_mock(state).await;
        let crash_dir = temp_crash_dir("refused");
        let config = test_config(trigger_url, crash_dir.clone());
        let mut input = input_with(b"refused-core").await;

        let outcome = tokio::time::timeout(
            Duration::from_secs(5),
            catch_crash(
                &test_client(),
                &config,
                8,
                6,
                "demo-app".to_string(),
                &mut input,
            ),
        )
        .await
        .unwrap()
        .unwrap();

        assert_eq!(
            outcome,
            CatcherOutcome::CoreFallback {
                core: crash_dir.join("core"),
            }
        );
        assert_eq!(reports.lock().unwrap().len(), 1);
        assert_eq!(
            tokio::fs::read(crash_dir.join("core")).await.unwrap(),
            b"refused-core".to_vec()
        );
        let _ = tokio::fs::remove_dir_all(&crash_dir).await;
    }
}
