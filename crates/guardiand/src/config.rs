use std::path::Path;

use aegis_core::engine::RouteSpec;
use anyhow::{bail, Context, Result};
use serde::Deserialize;

fn default_vx_bin() -> String {
    "vx".to_string()
}

fn default_probe_timeout_ms() -> u64 {
    2000
}

fn default_discover_interval_secs() -> u64 {
    5
}

/// Daemon settings from the local `aegis.toml` (separate from virtax's `cluster.toml`).
#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// `vx` binary used to talk to the cluster.
    #[serde(default = "default_vx_bin")]
    pub vx_bin: String,
    /// Optional `VIRTAX_API` override; on ctl the default is enough.
    #[serde(default)]
    pub virtax_api: Option<String>,
    /// Workers in order of failover preference.
    pub workers: Vec<String>,
    /// `device=network_id` pairs attached to replacements.
    #[serde(default)]
    pub networks: Vec<String>,
    /// Health check URL reached through the routed port (plain HTTP).
    pub probe_url: String,
    #[serde(default = "default_probe_timeout_ms")]
    pub probe_timeout_ms: u64,
    #[serde(default = "default_discover_interval_secs")]
    pub discover_interval_secs: u64,
    #[serde(default)]
    pub routes: Vec<RouteConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RouteConfig {
    pub port: String,
    pub device: String,
    pub guest_port: u16,
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("loading config {}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let config: Config = toml::from_str(text)?;
        config.validate()?;
        Ok(config)
    }

    fn validate(&self) -> Result<()> {
        if self.workers.is_empty() {
            bail!("config needs at least one worker");
        }
        if self.workers.iter().any(|worker| worker.trim().is_empty()) {
            bail!("worker names must not be empty");
        }
        if self.probe_url.trim().is_empty() {
            bail!("config needs a probe_url");
        }
        if self.probe_timeout_ms == 0 {
            bail!("probe_timeout_ms must be greater than zero");
        }
        if self.discover_interval_secs == 0 {
            bail!("discover_interval_secs must be greater than zero");
        }
        for network in &self.networks {
            if !valid_pair(network) {
                bail!("network must be device=network_id: {network}");
            }
        }
        for route in &self.routes {
            if route.port.trim().is_empty() || route.device.trim().is_empty() {
                bail!("routes need a port and a device");
            }
            if route.guest_port == 0 {
                bail!("route guest_port must not be zero");
            }
        }
        Ok(())
    }

    pub fn networks(&self) -> Vec<(String, String)> {
        self.networks
            .iter()
            .filter_map(|pair| pair.split_once('='))
            .map(|(device, network)| (device.trim().to_string(), network.trim().to_string()))
            .collect()
    }

    pub fn route_specs(&self) -> Vec<RouteSpec> {
        self.routes
            .iter()
            .map(|route| RouteSpec {
                port: route.port.clone(),
                device: route.device.clone(),
                guest_port: route.guest_port,
            })
            .collect()
    }
}

fn valid_pair(pair: &str) -> bool {
    matches!(
        pair.split_once('='),
        Some((left, right)) if !left.trim().is_empty() && !right.trim().is_empty()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_full_config() {
        let config = Config::parse(
            r#"
            vx_bin = "/usr/local/bin/vx"
            virtax_api = "http://127.0.0.1:7400"
            workers = ["worker-0", "worker-1"]
            networks = ["eth0=net_abc"]
            probe_url = "http://10.0.1.10:30000/health"
            probe_timeout_ms = 1500
            discover_interval_secs = 3

            [[routes]]
            port = "30000"
            device = "eth0"
            guest_port = 8080
            "#,
        )
        .unwrap();

        assert_eq!(config.vx_bin, "/usr/local/bin/vx");
        assert_eq!(config.virtax_api.as_deref(), Some("http://127.0.0.1:7400"));
        assert_eq!(config.workers, vec!["worker-0", "worker-1"]);
        assert_eq!(
            config.networks(),
            vec![("eth0".to_string(), "net_abc".to_string())]
        );
        assert_eq!(config.probe_timeout_ms, 1500);
        assert_eq!(config.discover_interval_secs, 3);
        assert_eq!(
            config.route_specs(),
            vec![RouteSpec {
                port: "30000".to_string(),
                device: "eth0".to_string(),
                guest_port: 8080,
            }]
        );
    }

    #[test]
    fn applies_defaults() {
        let config = Config::parse(
            r#"
            workers = ["worker-0"]
            probe_url = "http://10.0.1.10:30000/health"
            "#,
        )
        .unwrap();

        assert_eq!(config.vx_bin, "vx");
        assert_eq!(config.virtax_api, None);
        assert!(config.networks.is_empty());
        assert!(config.routes.is_empty());
        assert_eq!(config.probe_timeout_ms, 2000);
        assert_eq!(config.discover_interval_secs, 5);
    }

    #[test]
    fn rejects_invalid_configs() {
        let base = r#"
            workers = ["worker-0"]
            probe_url = "http://10.0.1.10:30000/health"
        "#;
        let missing_workers = "probe_url = \"http://10.0.1.10:30000/health\"\n";
        assert!(Config::parse(missing_workers).is_err());
        assert!(Config::parse(base).is_ok());

        let bad_network = format!("{base}\nnetworks = [\"eth0\"]\n");
        assert!(Config::parse(&bad_network).is_err());

        let zero_timeout = format!("{base}\nprobe_timeout_ms = 0\n");
        assert!(Config::parse(&zero_timeout).is_err());

        let bad_route = format!("{base}\n[[routes]]\nport = \"\"\ndevice = \"eth0\"\nguest_port = 0\n");
        assert!(Config::parse(&bad_route).is_err());
    }
}
