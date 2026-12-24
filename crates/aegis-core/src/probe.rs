use std::time::Duration;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

use crate::engine::Prober;

/// Plain-HTTP health prober for an app reached through a routed port.
#[derive(Debug, Clone)]
pub struct HttpProber {
    url: String,
    host: String,
    port: u16,
    path: String,
    timeout: Duration,
}

impl HttpProber {
    pub fn new(url: impl Into<String>) -> Result<Self> {
        let url = url.into();
        let (host, port, path) = parse_http_url(&url)?;
        Ok(Self {
            url,
            host,
            port,
            path,
            timeout: Duration::from_secs(2),
        })
    }

    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    async fn request(&self) -> Result<()> {
        let fut = async {
            let mut stream = TcpStream::connect((self.host.as_str(), self.port)).await?;
            let request = format!(
                "GET {} HTTP/1.1\r\nHost: {}:{}\r\nUser-Agent: aegis-probe\r\nConnection: close\r\n\r\n",
                self.path, self.host, self.port
            );
            stream.write_all(request.as_bytes()).await?;

            let mut buf = [0u8; 64];
            let mut read = 0;
            loop {
                let n = stream.read(&mut buf[read..]).await?;
                if n == 0 {
                    break;
                }
                read += n;
                if buf[..read].windows(2).any(|window| window == b"\r\n") || read == buf.len() {
                    break;
                }
            }

            let response = String::from_utf8_lossy(&buf[..read]);
            let line = response.lines().next().unwrap_or_default();
            let code = line.split_whitespace().nth(1).unwrap_or_default();
            if code.starts_with('2') {
                Ok(())
            } else {
                bail!("unexpected status line: {line:?}");
            }
        };

        tokio::time::timeout(self.timeout, fut)
            .await
            .context("probe timed out")??;
        Ok(())
    }
}

#[async_trait]
impl Prober for HttpProber {
    async fn probe(&self, _machine: &str) -> bool {
        match self.request().await {
            Ok(()) => true,
            Err(err) => {
                tracing::debug!(url = %self.url, error = %err, "health probe failed");
                false
            }
        }
    }
}

fn parse_http_url(url: &str) -> Result<(String, u16, String)> {
    let rest = url
        .strip_prefix("http://")
        .with_context(|| format!("probe url must start with http://: {url}"))?;
    let (authority, path) = match rest.find('/') {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if authority.is_empty() {
        bail!("probe url has no host: {url}");
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => {
            let port: u16 = port
                .parse()
                .with_context(|| format!("invalid probe url port: {url}"))?;
            (host, port)
        }
        None => (authority, 80),
    };
    if host.is_empty() {
        bail!("probe url has no host: {url}");
    }
    Ok((host.to_string(), port, path.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_http_urls() {
        assert_eq!(
            parse_http_url("http://127.0.0.1:30000/health").unwrap(),
            ("127.0.0.1".to_string(), 30000, "/health".to_string())
        );
        assert_eq!(
            parse_http_url("http://app.local").unwrap(),
            ("app.local".to_string(), 80, "/".to_string())
        );
        assert!(parse_http_url("https://127.0.0.1:30000/health").is_err());
        assert!(parse_http_url("http://:30000/health").is_err());
        assert!(parse_http_url("http://127.0.0.1:notaport/health").is_err());
    }

    async fn listener_responding(status: &'static str) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf).await;
            let response =
                format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            let _ = stream.write_all(response.as_bytes()).await;
        });
        format!("http://{addr}/health")
    }

    #[tokio::test]
    async fn probes_healthy_and_unhealthy_responses() {
        let ok = HttpProber::new(listener_responding("200 OK").await).unwrap();
        assert!(ok.probe("mch_1").await);

        let failing = HttpProber::new(listener_responding("503 Service Unavailable").await).unwrap();
        assert!(!failing.probe("mch_1").await);
    }

    #[tokio::test]
    async fn treats_refused_and_slow_servers_as_unhealthy() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let refused = HttpProber::new(format!("http://{addr}/health")).unwrap();
        assert!(!refused.probe("mch_1").await);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (_stream, _) = listener.accept().await.unwrap();
            tokio::time::sleep(Duration::from_secs(5)).await;
        });
        let slow = HttpProber::new(format!("http://{addr}/health"))
            .unwrap()
            .with_timeout(Duration::from_millis(50));
        assert!(!slow.probe("mch_1").await);
    }
}
