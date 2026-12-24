use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use hmac::{Hmac, Mac};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

type HmacSha256 = Hmac<Sha256>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AwsCredentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

#[async_trait]
pub trait CredentialsProvider: Send + Sync {
    async fn credentials(&self) -> Result<AwsCredentials>;
}

#[derive(Debug, Clone)]
pub struct StaticCredentials(pub AwsCredentials);

#[async_trait]
impl CredentialsProvider for StaticCredentials {
    async fn credentials(&self) -> Result<AwsCredentials> {
        Ok(self.0.clone())
    }
}

/// Fetches temporary role credentials from the EC2 instance metadata service (IMDSv2).
#[derive(Debug, Clone)]
pub struct ImdsCredentials {
    client: reqwest::Client,
    base_url: String,
    ttl_secs: u64,
}

impl ImdsCredentials {
    pub fn new() -> Result<Self> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(2))
            .no_proxy()
            .build()
            .context("building IMDS HTTP client")?;
        Ok(Self::with_client(client))
    }

    pub fn with_client(client: reqwest::Client) -> Self {
        Self {
            client,
            base_url: "http://169.254.169.254".to_string(),
            ttl_secs: 21600,
        }
    }

    pub fn with_base_url(mut self, base_url: impl Into<String>) -> Self {
        self.base_url = base_url.into();
        self
    }

    pub fn with_ttl_secs(mut self, ttl_secs: u64) -> Self {
        self.ttl_secs = ttl_secs;
        self
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ImdsCredentialDocument {
    code: Option<String>,
    access_key_id: String,
    secret_access_key: String,
    token: Option<String>,
}

#[async_trait]
impl CredentialsProvider for ImdsCredentials {
    async fn credentials(&self) -> Result<AwsCredentials> {
        let base = self.base_url.trim_end_matches('/');
        let token_resp = self
            .client
            .put(format!("{base}/latest/api/token"))
            .header(
                "X-aws-ec2-metadata-token-ttl-seconds",
                self.ttl_secs.to_string(),
            )
            .send()
            .await
            .context("requesting IMDSv2 token")?;
        let token = token_resp
            .error_for_status()
            .context("IMDSv2 token request failed")?
            .text()
            .await
            .context("reading IMDSv2 token")?
            .trim()
            .to_string();
        if token.is_empty() {
            bail!("IMDSv2 returned an empty token");
        }

        let role_resp = self
            .client
            .get(format!(
                "{base}/latest/meta-data/iam/security-credentials/"
            ))
            .header("X-aws-ec2-metadata-token", &token)
            .send()
            .await
            .context("listing instance role from IMDS")?;
        let role_body = role_resp
            .error_for_status()
            .context("IMDS role listing failed (is an IAM role attached to this instance?)")?
            .text()
            .await
            .context("reading IMDS role listing")?;
        let role = role_body
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .context("IMDS returned no instance role name")?
            .to_string();

        let creds_resp = self
            .client
            .get(format!(
                "{base}/latest/meta-data/iam/security-credentials/{role}"
            ))
            .header("X-aws-ec2-metadata-token", &token)
            .send()
            .await
            .context("fetching instance role credentials from IMDS")?;
        let creds_body = creds_resp
            .error_for_status()
            .context("IMDS role credentials request failed")?
            .text()
            .await
            .context("reading IMDS role credentials")?;
        let doc: ImdsCredentialDocument =
            serde_json::from_str(&creds_body).context("parsing IMDS role credentials")?;
        if let Some(code) = &doc.code {
            if code != "Success" {
                bail!("IMDS role credentials returned code {code:?}");
            }
        }
        if doc.access_key_id.is_empty() || doc.secret_access_key.is_empty() {
            bail!("IMDS role credentials are incomplete");
        }
        Ok(AwsCredentials {
            access_key_id: doc.access_key_id,
            secret_access_key: doc.secret_access_key,
            session_token: doc.token.filter(|token| !token.is_empty()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedRequestHeaders {
    pub amz_date: String,
    pub security_token: Option<String>,
    pub authorization: String,
}

fn sha256_hex(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut mac = HmacSha256::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

/// Formats a timestamp as the SigV4 `(YYYYMMDD, YYYYMMDDTHHMMSSZ)` pair.
pub fn format_aws_date(time: SystemTime) -> (String, String) {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let date = format!("{year:04}{month:02}{day:02}");
    let amz_date = format!(
        "{date}T{:02}{:02}{:02}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60
    );
    (date, amz_date)
}

/// Creates the SigV4 headers for an EC2 Query API POST to the endpoint root.
#[allow(clippy::too_many_arguments)]
pub fn sign_aws_request(
    method: &str,
    host: &str,
    path: &str,
    region: &str,
    service: &str,
    content_type: &str,
    body: &[u8],
    credentials: &AwsCredentials,
    now: SystemTime,
) -> SignedRequestHeaders {
    let (date, amz_date) = format_aws_date(now);
    let mut headers: Vec<(&str, String)> = vec![
        ("content-type", content_type.trim().to_string()),
        ("host", host.to_string()),
        ("x-amz-date", amz_date.clone()),
    ];
    if let Some(token) = &credentials.session_token {
        headers.push(("x-amz-security-token", token.trim().to_string()));
    }
    headers.sort_by(|a, b| a.0.cmp(b.0));

    let canonical_headers: String = headers
        .iter()
        .map(|(name, value)| format!("{name}:{value}\n"))
        .collect();
    let signed_headers: String = headers
        .iter()
        .map(|(name, _)| *name)
        .collect::<Vec<_>>()
        .join(";");
    let canonical_request = format!(
        "{method}\n{path}\n\n{canonical_headers}\n{signed_headers}\n{}",
        sha256_hex(body)
    );
    let scope = format!("{date}/{region}/{service}/aws4_request");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{}",
        sha256_hex(canonical_request.as_bytes())
    );

    let secret = format!("AWS4{}", credentials.secret_access_key);
    let k_date = hmac_sha256(secret.as_bytes(), date.as_bytes());
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, service.as_bytes());
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex::encode(hmac_sha256(&k_signing, string_to_sign.as_bytes()));
    let authorization = format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed_headers}, Signature={signature}",
        credentials.access_key_id
    );

    SignedRequestHeaders {
        amz_date,
        security_token: credentials.session_token.clone(),
        authorization,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn unix(secs: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(secs)
    }

    #[test]
    fn formats_aws_dates() {
        assert_eq!(
            format_aws_date(unix(0)),
            ("19700101".to_string(), "19700101T000000Z".to_string())
        );
        assert_eq!(
            format_aws_date(unix(951_782_400)),
            ("20000229".to_string(), "20000229T000000Z".to_string())
        );
        assert_eq!(
            format_aws_date(unix(1_798_128_000)),
            ("20261224".to_string(), "20261224T160000Z".to_string())
        );
    }

    #[test]
    fn signs_ec2_post_request() {
        let credentials = AwsCredentials {
            access_key_id: "AKIDEXAMPLE".to_string(),
            secret_access_key: "wJalrXUtnFEMI/K7MDENG+bPxRfiCYEXAMPLEKEY".to_string(),
            session_token: Some("session-token-example".to_string()),
        };
        let signed = sign_aws_request(
            "POST",
            "example.amazonaws.com",
            "/",
            "eu-north-1",
            "ec2",
            "application/x-www-form-urlencoded",
            b"Action=DescribeInstances&Version=2016-11-15",
            &credentials,
            unix(1_798_128_000),
        );
        assert_eq!(signed.amz_date, "20261224T160000Z");
        assert_eq!(
            signed.security_token.as_deref(),
            Some("session-token-example")
        );
        assert_eq!(
            signed.authorization,
            "AWS4-HMAC-SHA256 Credential=AKIDEXAMPLE/20261224/eu-north-1/ec2/aws4_request, SignedHeaders=content-type;host;x-amz-date;x-amz-security-token, Signature=c7940af139e813e4cd9b7581f47840e9200b9a3c2e84fd028ac7ff964cb48650"
        );
    }

    #[test]
    fn signs_request_without_session_token() {
        let credentials = AwsCredentials {
            access_key_id: "AKIDEXAMPLE".to_string(),
            secret_access_key: "secret".to_string(),
            session_token: None,
        };
        let signed = sign_aws_request(
            "POST",
            "example.amazonaws.com",
            "/",
            "eu-north-1",
            "ec2",
            "application/x-www-form-urlencoded",
            b"Action=DescribeInstances&Version=2016-11-15",
            &credentials,
            unix(1_798_128_000),
        );
        assert!(
            signed
                .authorization
                .contains("SignedHeaders=content-type;host;x-amz-date,")
        );
        assert!(!signed.authorization.contains("x-amz-security-token"));
    }

    async fn read_http_request(
        stream: &mut tokio::net::TcpStream,
    ) -> (String, String, String) {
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
        let body = String::from_utf8_lossy(&buf[header_end..header_end + content_length])
            .to_string();
        let request_line = headers.lines().next().unwrap_or_default().to_string();
        (request_line, headers, body)
    }

    async fn respond(stream: &mut tokio::net::TcpStream, status: u16, body: &str) {
        let response = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(response.as_bytes()).await.unwrap();
        stream.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn imds_fetches_role_credentials_with_token() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let (line, headers, body) = read_http_request(&mut stream).await;
                let lower_headers = headers.to_ascii_lowercase();
                assert!(body.is_empty());
                if line.starts_with("PUT /latest/api/token ") {
                    assert!(
                        lower_headers.contains("x-aws-ec2-metadata-token-ttl-seconds: 21600")
                    );
                    respond(&mut stream, 200, "imds-token").await;
                } else if line
                    .starts_with("GET /latest/meta-data/iam/security-credentials/ ")
                {
                    assert!(lower_headers.contains("x-aws-ec2-metadata-token: imds-token"));
                    respond(&mut stream, 200, "aegis-ctl-role\n").await;
                } else if line
                    .starts_with("GET /latest/meta-data/iam/security-credentials/aegis-ctl-role ")
                {
                    assert!(lower_headers.contains("x-aws-ec2-metadata-token: imds-token"));
                    respond(
                        &mut stream,
                        200,
                        r#"{"Code":"Success","AccessKeyId":"ASIAEXAMPLE","SecretAccessKey":"secret-example","Token":"session-token","Expiration":"2026-12-24T22:00:00Z"}"#,
                    )
                    .await;
                } else {
                    panic!("unexpected request: {line}");
                }
            }
        });

        let imds = ImdsCredentials::new()
            .unwrap()
            .with_base_url(format!("http://{addr}"));
        let creds = imds.credentials().await.unwrap();
        assert_eq!(creds.access_key_id, "ASIAEXAMPLE");
        assert_eq!(creds.secret_access_key, "secret-example");
        assert_eq!(creds.session_token.as_deref(), Some("session-token"));
        server.await.unwrap();
    }
}
