use std::collections::BTreeMap;

/// Protection settings read from a machine's labels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProtectConfig {
    pub enabled: bool,
    pub interval_secs: u64,
    pub keep: usize,
}

impl Default for ProtectConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_secs: 10,
            keep: 3,
        }
    }
}

/// Reads `ha`, `ha.interval` and `ha.keep` from a machine's labels.
pub fn parse_protect_config(labels: &BTreeMap<String, String>) -> ProtectConfig {
    let mut cfg = ProtectConfig::default();

    if let Some(value) = labels.get("ha") {
        cfg.enabled = value == "true";
    }
    if let Some(secs) = labels
        .get("ha.interval")
        .and_then(|v| v.parse::<u64>().ok())
    {
        if secs > 0 {
            cfg.interval_secs = secs;
        }
    }
    if let Some(keep) = labels.get("ha.keep").and_then(|v| v.parse::<usize>().ok()) {
        if keep > 0 {
            cfg.keep = keep;
        }
    }
    cfg
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn defaults_when_absent() {
        let cfg = parse_protect_config(&BTreeMap::new());
        assert!(!cfg.enabled);
        assert_eq!(cfg.interval_secs, 10);
        assert_eq!(cfg.keep, 3);
    }

    #[test]
    fn reads_values() {
        let cfg = parse_protect_config(&labels(&[
            ("ha", "true"),
            ("ha.interval", "5"),
            ("ha.keep", "4"),
        ]));
        assert_eq!(
            cfg,
            ProtectConfig {
                enabled: true,
                interval_secs: 5,
                keep: 4,
            }
        );
    }

    #[test]
    fn ignores_bad_values() {
        let cfg = parse_protect_config(&labels(&[
            ("ha", "true"),
            ("ha.interval", "0"),
            ("ha.keep", "x"),
        ]));
        assert_eq!(
            cfg,
            ProtectConfig {
                enabled: true,
                interval_secs: 10,
                keep: 3,
            }
        );
    }
}
