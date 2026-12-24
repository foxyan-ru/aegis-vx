use crate::cluster::PointId;

/// One rolling point of a protected machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointRecord {
    pub id: PointId,
    pub seq: u64,
    pub healthy: bool,
}

/// Newest healthy point, ignoring unhealthy ones.
pub fn choose_point(points: &[PointRecord]) -> Option<&PointRecord> {
    points.iter().filter(|p| p.healthy).max_by_key(|p| p.seq)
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
}
