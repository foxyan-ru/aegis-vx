use crate::cluster::PointId;

/// One rolling point of a protected machine.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PointRecord {
    pub id: PointId,
    pub seq: u64,
    pub healthy: bool,
}

/// Newest healthy point, ignoring unhealthy ones.
pub fn choose_point(points: &[PointRecord]) -> Option<&PointRecord> {
    points.iter().filter(|p| p.healthy).max_by_key(|p| p.seq)
}

/// Healthy points at or before `before_seq`, newest first.
pub fn healthy_before(points: &[PointRecord], before_seq: u64) -> Vec<&PointRecord> {
    let mut chosen: Vec<&PointRecord> = points
        .iter()
        .filter(|p| p.healthy && p.seq <= before_seq)
        .collect();
    chosen.sort_by_key(|p| std::cmp::Reverse(p.seq));
    chosen
}

/// Rolling points of one protected machine, in capture order.
#[derive(serde::Serialize, serde::Deserialize, Debug, Default, Clone)]
pub struct PointHistory {
    points: Vec<PointRecord>,
    next_seq: u64,
}

impl PointHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&mut self, id: impl Into<String>, healthy: bool) -> PointRecord {
        self.next_seq += 1;
        let record = PointRecord {
            id: id.into(),
            seq: self.next_seq,
            healthy,
        };
        self.points.push(record.clone());
        record
    }

    pub fn current_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn points(&self) -> &[PointRecord] {
        &self.points
    }

    pub fn mark_unhealthy(&mut self, id: &str) {
        for point in &mut self.points {
            if point.id == id {
                point.healthy = false;
            }
        }
    }

    pub fn forget(&mut self, id: &str) {
        self.points.retain(|point| point.id != id);
    }

    /// Healthy points at or before `before_seq`, newest first.
    pub fn candidates(&self, before_seq: u64) -> Vec<&PointRecord> {
        healthy_before(&self.points, before_seq)
    }

    pub fn newest_healthy(&self, before_seq: u64) -> Option<&PointRecord> {
        self.candidates(before_seq).into_iter().next()
    }

    /// IDs to delete: every unhealthy point, plus healthy points older than the newest `keep`.
    pub fn prune_targets(&self, keep: usize) -> Vec<PointId> {
        let mut healthy: Vec<&PointRecord> =
            self.points.iter().filter(|point| point.healthy).collect();
        healthy.sort_by_key(|point| point.seq);
        let excess = healthy.len().saturating_sub(keep);
        let mut targets: Vec<PointId> = healthy
            .iter()
            .take(excess)
            .map(|point| point.id.clone())
            .collect();
        targets.extend(
            self.points
                .iter()
                .filter(|point| !point.healthy)
                .map(|point| point.id.clone()),
        );
        targets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, seq: u64, healthy: bool) -> PointRecord {
        PointRecord {
            id: id.to_string(),
            seq,
            healthy,
        }
    }

    #[test]
    fn picks_newest_healthy() {
        let points = [
            record("p1", 1, true),
            record("p2", 2, false),
            record("p3", 3, true),
        ];
        assert_eq!(choose_point(&points).map(|p| p.id.as_str()), Some("p3"));
    }

    #[test]
    fn none_without_healthy_points() {
        let points = [record("p1", 1, false), record("p2", 2, false)];
        assert!(choose_point(&points).is_none());
        assert!(choose_point(&[]).is_none());
    }

    #[test]
    fn ignores_points_after_the_first_sign_of_trouble() {
        let points = [
            record("p1", 1, true),
            record("p2", 2, true),
            record("crash", 3, true),
        ];
        let ids: Vec<&str> = healthy_before(&points, 2)
            .into_iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(ids, vec!["p2", "p1"]);
    }

    #[test]
    fn history_sequences_and_prunes() {
        let mut history = PointHistory::new();
        let p1 = history.record("p1", true);
        let p2 = history.record("p2", true);
        let p3 = history.record("p3", false);
        history.record("p4", true);
        assert_eq!((p1.seq, p2.seq, p3.seq), (1, 2, 3));
        assert_eq!(history.current_seq(), 4);

        assert_eq!(
            history.prune_targets(2),
            vec!["p1".to_string(), "p3".to_string()]
        );

        history.mark_unhealthy("p2");
        assert_eq!(
            history.prune_targets(2),
            vec!["p2".to_string(), "p3".to_string()]
        );
        history.forget("p3");
        assert!(history.points().iter().all(|point| point.id != "p3"));
    }
}
