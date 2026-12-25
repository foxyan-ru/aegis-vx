use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use reqwest::Url;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::aws::{sign_aws_request, AwsCredentials, CredentialsProvider};

/// Stops a dead worker so its old machine cannot keep acting.
#[async_trait]
pub trait Fencer: Send + Sync {
    async fn fence(&self, worker: &str) -> Result<()>;
}

/// Fail-closed placeholder used when no EC2 configuration is present.
#[derive(Debug, Default, Clone)]
pub struct LoggingFencer;

#[async_trait]
impl Fencer for LoggingFencer {
    async fn fence(&self, worker: &str) -> Result<()> {
        tracing::warn!(
            worker,
            "fence requested but EC2 fencing is not configured (logging placeholder)"
        );
        bail!("EC2 fencing is not configured; refusing to report worker {worker:?} as fenced")
    }
}

const EC2_API_VERSION: &str = "2016-11-15";
const FORM_CONTENT_TYPE: &str = "application/x-www-form-urlencoded";

/// Fences workers by stopping their EC2 instances through the EC2 Query API
/// and waiting until the instance state is `stopped`.
pub struct Ec2Fencer {
    client: reqwest::Client,
    endpoint: String,
    host: String,
    region: String,
    instances: BTreeMap<String, String>,
    credentials: Arc<dyn CredentialsProvider>,
    poll_interval: Duration,
    stop_timeout: Duration,
}

impl Ec2Fencer {
    pub fn new(
        region: impl Into<String>,
        instances: BTreeMap<String, String>,
        credentials: Arc<dyn CredentialsProvider>,
    ) -> Result<Self> {
        let region = region.into().trim().to_string();
        if region.is_empty() {
            bail!("EC2 region must not be empty");
        }
        for (worker, instance_id) in &instances {
            validate_instance_id(worker, instance_id)?;
        }
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .context("building EC2 HTTP client")?;
        let endpoint = format!("https://ec2.{region}.amazonaws.com/");
        let mut fencer = Self {
            client,
            endpoint: String::new(),
            host: String::new(),
            region,
            instances,
            credentials,
            poll_interval: Duration::from_secs(2),
            stop_timeout: Duration::from_secs(180),
        };
        fencer.apply_endpoint(&endpoint)?;
        Ok(fencer)
    }

    /// Overrides the EC2 API endpoint (for tests or a custom VPC endpoint).
    pub fn with_endpoint(mut self, endpoint: &str) -> Result<Self> {
        self.apply_endpoint(endpoint)?;
        Ok(self)
    }

    pub fn with_poll_interval(mut self, poll_interval: Duration) -> Self {
        self.poll_interval = poll_interval.max(Duration::from_millis(1));
        self
    }

    pub fn with_stop_timeout(mut self, stop_timeout: Duration) -> Self {
        self.stop_timeout = stop_timeout;
        self
    }

    fn apply_endpoint(&mut self, endpoint: &str) -> Result<()> {
        let url =
            Url::parse(endpoint).with_context(|| format!("invalid EC2 endpoint {endpoint:?}"))?;
        let scheme = url.scheme();
        if scheme != "https" && scheme != "http" {
            bail!("unsupported EC2 endpoint scheme {scheme:?}");
        }
        if !url.path().is_empty() && url.path() != "/" {
            bail!("EC2 endpoint must not include a path");
        }
        if url.query().is_some() || url.fragment().is_some() {
            bail!("EC2 endpoint must not include a query or fragment");
        }
        let hostname = url.host_str().context("EC2 endpoint is missing a host")?;
        let host = match url.port() {
            Some(port) => format!("{hostname}:{port}"),
            None => hostname.to_string(),
        };
        self.endpoint = format!("{scheme}://{host}/");
        self.host = host;
        Ok(())
    }

    fn instance_id_for(&self, worker: &str) -> Result<&str> {
        let instance_id = self
            .instances
            .get(worker)
            .with_context(|| format!("no EC2 instance id configured for worker {worker:?}"))?;
        validate_instance_id(worker, instance_id)?;
        Ok(instance_id)
    }

    async fn call_ec2(&self, credentials: &AwsCredentials, body: String) -> Result<String> {
        let signed = sign_aws_request(
            "POST",
            &self.host,
            "/",
            &self.region,
            "ec2",
            FORM_CONTENT_TYPE,
            body.as_bytes(),
            credentials,
            SystemTime::now(),
        );
        let mut request = self
            .client
            .post(&self.endpoint)
            .header("content-type", FORM_CONTENT_TYPE)
            .header("x-amz-date", &signed.amz_date)
            .header("authorization", &signed.authorization)
            .body(body);
        if let Some(token) = &signed.security_token {
            request = request.header("x-amz-security-token", token);
        }
        let response = request.send().await.context("calling EC2 API")?;
        let status = response.status();
        let text = response.text().await.context("reading EC2 API response")?;
        if !status.is_success() {
            bail!("EC2 API returned {status}: {}", snippet(&text));
        }
        Ok(text)
    }

    async fn wait_until_stopped(
        &self,
        credentials: &AwsCredentials,
        instance_id: &str,
    ) -> Result<()> {
        let deadline = tokio::time::Instant::now() + self.stop_timeout;
        loop {
            let body = format!(
                "Action=DescribeInstances&InstanceId.1={instance_id}&Version={EC2_API_VERSION}"
            );
            let xml = self.call_ec2(credentials, body).await?;
            let state = parse_instance_state(&xml)?;
            match state.as_str() {
                "stopped" => return Ok(()),
                "terminated" => {
                    tracing::warn!(
                        instance_id,
                        "worker instance was terminated while waiting for it to stop"
                    );
                    return Ok(());
                }
                "pending" | "running" | "stopping" | "shutting-down" => {}
                other => bail!("unexpected EC2 instance state {other:?}"),
            }
            let now = tokio::time::Instant::now();
            if now >= deadline {
                bail!(
                    "timed out after {:?} waiting for EC2 instance {instance_id} to stop (last state: {state})",
                    self.stop_timeout
                );
            }
            tokio::time::sleep(self.poll_interval.min(deadline - now)).await;
        }
    }
}

#[async_trait]
impl Fencer for Ec2Fencer {
    async fn fence(&self, worker: &str) -> Result<()> {
        let instance_id = self.instance_id_for(worker)?;
        let credentials = self.credentials.credentials().await?;
        tracing::info!(worker, instance_id, "fencing worker via EC2 StopInstances");
        let body =
            format!("Action=StopInstances&InstanceId.1={instance_id}&Version={EC2_API_VERSION}");
        self.call_ec2(&credentials, body).await?;
        self.wait_until_stopped(&credentials, instance_id).await?;
        tracing::info!(worker, instance_id, "worker EC2 instance is stopped");
        Ok(())
    }
}

pub fn validate_instance_id(worker: &str, instance_id: &str) -> Result<()> {
    let valid = instance_id
        .strip_prefix("i-")
        .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_alphanumeric()));
    if !valid {
        bail!("invalid EC2 instance id {instance_id:?} for worker {worker:?} (expected i-...)");
    }
    Ok(())
}

fn parse_instance_state(xml: &str) -> Result<String> {
    let start = xml.find("<instanceState>").with_context(|| {
        format!(
            "DescribeInstances response has no instanceState: {}",
            snippet(xml)
        )
    })? + "<instanceState>".len();
    let rest = &xml[start..];
    let end = rest
        .find("</instanceState>")
        .context("DescribeInstances response has an unterminated instanceState")?;
    let block = &rest[..end];
    let name_start = block
        .find("<name>")
        .context("DescribeInstances instanceState has no state name")?
        + "<name>".len();
    let name_rest = &block[name_start..];
    let name_end = name_rest
        .find("</name>")
        .context("DescribeInstances instanceState has an unterminated state name")?;
    Ok(name_rest[..name_end].trim().to_string())
}

fn snippet(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.chars().count() > 300 {
        format!("{}...", collapsed.chars().take(300).collect::<String>())
    } else {
        collapsed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aws::StaticCredentials;
    use std::collections::VecDeque;
    use std::sync::Mutex;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};

    type Captured = Arc<Mutex<Vec<(String, String, String)>>>;

    #[tokio::test]
    async fn logging_fencer_fails_closed() {
        let error = LoggingFencer.fence("worker-0").await.unwrap_err();
        assert!(error.to_string().contains("not configured"));
    }

    async fn read_request(stream: &mut TcpStream) -> (String, String, String) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let header_end = loop {
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "client closed before sending headers");
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let headers = String::from_utf8_lossy(&buf[..header_end]).to_string();
        let content_length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                if name.eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        while buf.len() < header_end + content_length {
            let n = stream.read(&mut chunk).await.unwrap();
            assert!(n > 0, "client closed before sending body");
            buf.extend_from_slice(&chunk[..n]);
        }
        let body =
            String::from_utf8_lossy(&buf[header_end..header_end + content_length]).to_string();
        let request_line = headers.lines().next().unwrap_or_default().to_string();
        (request_line, headers, body)
    }

    async fn write_response(stream: &mut TcpStream, status: u16, body: &str) {
        let response = format!(
            "HTTP/1.1 {status} Test\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
    }

    fn describe_xml(state: &str) -> String {
        format!(
            "<DescribeInstancesResponse xmlns=\"http://ec2.amazonaws.com/doc/2016-11-15/\"><reservationSet><item><instancesSet><item><instanceId>i-0123456789abcdef0</instanceId><instanceState><code>16</code><name>{state}</name></instanceState></item></instancesSet></item></reservationSet></DescribeInstancesResponse>"
        )
    }

    async fn spawn_mock_ec2(
        states: Vec<&'static str>,
        fallback_state: &'static str,
    ) -> (u16, Captured, tokio::task::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let captured: Captured = Arc::new(Mutex::new(Vec::new()));
        let states = Arc::new(Mutex::new(
            states
                .into_iter()
                .map(String::from)
                .collect::<VecDeque<_>>(),
        ));
        let captured_server = Arc::clone(&captured);
        let handle = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let (line, headers, body) = read_request(&mut stream).await;
                captured_server
                    .lock()
                    .unwrap()
                    .push((line, headers, body.clone()));
                if body.starts_with("Action=StopInstances") {
                    write_response(
                        &mut stream,
                        200,
                        "<StopInstancesResponse xmlns=\"http://ec2.amazonaws.com/doc/2016-11-15/\"><instancesSet><item><instanceId>i-0123456789abcdef0</instanceId><currentState><code>64</code><name>stopping</name></currentState></item></instancesSet></StopInstancesResponse>",
                    )
                    .await;
                } else if body.starts_with("Action=DescribeInstances") {
                    let state = states
                        .lock()
                        .unwrap()
                        .pop_front()
                        .unwrap_or_else(|| fallback_state.to_string());
                    write_response(&mut stream, 200, &describe_xml(&state)).await;
                } else {
                    write_response(&mut stream, 400, "<Response><Errors><Error><Code>InvalidAction</Code></Error></Errors></Response>").await;
                }
            }
        });
        (addr.port(), captured, handle)
    }

    fn test_fencer(port: u16) -> Ec2Fencer {
        let credentials: Arc<dyn CredentialsProvider> =
            Arc::new(StaticCredentials(AwsCredentials {
                access_key_id: "AKIDTEST".to_string(),
                secret_access_key: "secret-test".to_string(),
                session_token: Some("session-token-test".to_string()),
            }));
        let mut instances = BTreeMap::new();
        instances.insert("worker-0".to_string(), "i-0123456789abcdef0".to_string());
        Ec2Fencer::new("eu-north-1", instances, credentials)
            .unwrap()
            .with_endpoint(&format!("http://127.0.0.1:{port}/"))
            .unwrap()
            .with_poll_interval(Duration::from_millis(5))
            .with_stop_timeout(Duration::from_secs(2))
    }

    #[tokio::test]
    async fn stops_worker_and_waits_until_stopped() {
        let (port, captured, server) =
            spawn_mock_ec2(vec!["running", "stopping", "stopped"], "stopped").await;
        let fencer = test_fencer(port);
        fencer.fence("worker-0").await.unwrap();
        server.abort();

        let requests = captured.lock().unwrap();
        assert_eq!(requests.len(), 4);
        assert_eq!(
            requests[0].2,
            "Action=StopInstances&InstanceId.1=i-0123456789abcdef0&Version=2016-11-15"
        );
        let stop_headers = requests[0].1.to_ascii_lowercase();
        assert!(stop_headers.contains("authorization: aws4-hmac-sha256 credential=akidtest/"));
        assert!(stop_headers.contains("x-amz-security-token: session-token-test"));
        assert!(stop_headers.contains("content-type: application/x-www-form-urlencoded"));
        assert!(stop_headers.contains("x-amz-date: "));
        for request in &requests[1..] {
            assert_eq!(
                request.2,
                "Action=DescribeInstances&InstanceId.1=i-0123456789abcdef0&Version=2016-11-15"
            );
        }
    }

    #[tokio::test]
    async fn rejects_unknown_worker_without_calling_ec2() {
        let fencer = test_fencer(9);
        let error = fencer.fence("worker-9").await.unwrap_err();
        assert!(error.to_string().contains("no EC2 instance id configured"));
    }

    #[tokio::test]
    async fn times_out_when_instance_never_stops() {
        let (port, _captured, server) = spawn_mock_ec2(vec!["running"], "running").await;
        let fencer = test_fencer(port).with_stop_timeout(Duration::from_millis(40));
        let error = fencer.fence("worker-0").await.unwrap_err();
        server.abort();
        assert!(error.to_string().contains("timed out"));
        assert!(error.to_string().contains("running"));
    }

    #[tokio::test]
    async fn reports_ec2_http_errors() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let _ = read_request(&mut stream).await;
            write_response(
                &mut stream,
                403,
                "<Response><Errors><Error><Code>UnauthorizedOperation</Code><Message>not authorized</Message></Error></Errors></Response>",
            )
            .await;
        });
        let fencer = test_fencer(port);
        let error = fencer.fence("worker-0").await.unwrap_err();
        server.await.unwrap();
        let message = error.to_string();
        assert!(message.contains("403"), "{message}");
        assert!(message.contains("UnauthorizedOperation"), "{message}");
    }

    #[test]
    fn rejects_invalid_instance_ids() {
        assert!(validate_instance_id("worker-0", "i-0123456789abcdef0").is_ok());
        assert!(validate_instance_id("worker-0", "0123456789abcdef0").is_err());
        assert!(validate_instance_id("worker-0", "i-").is_err());
        assert!(validate_instance_id("worker-0", "i-abc&Action=Evil").is_err());
    }

    #[test]
    fn parses_instance_state_from_xml() {
        assert_eq!(
            parse_instance_state(&describe_xml("stopped")).unwrap(),
            "stopped"
        );
        assert!(parse_instance_state("<Response/>").is_err());
    }

    #[test]
    fn built_fencer_uses_regional_endpoint() {
        let credentials: Arc<dyn CredentialsProvider> =
            Arc::new(StaticCredentials(AwsCredentials {
                access_key_id: "AKIDTEST".to_string(),
                secret_access_key: "secret-test".to_string(),
                session_token: None,
            }));
        let fencer = Ec2Fencer::new("eu-north-1", BTreeMap::new(), credentials).unwrap();
        assert_eq!(fencer.endpoint, "https://ec2.eu-north-1.amazonaws.com/");
        assert_eq!(fencer.host, "ec2.eu-north-1.amazonaws.com");
    }
}
