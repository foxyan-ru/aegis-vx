use crate::failover::PointRecord;

/// IDs of points to delete: everything older than the newest `keep`, oldest first.
pub fn points_to_prune(points: &[PointRecord], keep: usize) -> Vec<String> {
    let mut ordered: Vec<&PointRecord> = points.iter().collect();
    ordered.sort_by_key(|p| p.seq);
    let excess = ordered.len().saturating_sub(keep);
    ordered.iter().take(excess).map(|p| p.id.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(id: &str, seq: u64) -> PointRecord {
        PointRecord {
            id: id.to_string(),
            seq,
            healthy: true,
        }
    }

    #[test]
    fn prunes_oldest_beyond_keep() {
        let points = [
            record("p3", 3),
            record("p1", 1),
            record("p4", 4),
            record("p2", 2),
        ];
        assert_eq!(
            points_to_prune(&points, 2),
            vec!["p1".to_string(), "p2".to_string()]
        );
        assert_eq!(points_to_prune(&points, 4), Vec::<String>::new());
        assert_eq!(points_to_prune(&[], 3), Vec::<String>::new());
    }
}
