use std::sync::{Arc, Mutex};

use anyhow::Result;
use async_trait::async_trait;

pub type MachineId = String;
pub type PointId = String;

/// Everything the daemon needs from virtax, behind one trait.
/// The real implementation shells out to `vx ... --json`; tests use `FakeCluster`.
#[async_trait]
pub trait Cluster: Send + Sync {
    async fn capture(&self, machine: &str) -> Result<PointId>;
    async fn wait_ready(&self, point: &str) -> Result<()>;
    async fn start_from_point(&self, point: &str, worker: &str) -> Result<MachineId>;
    async fn route_port(&self, port: &str, machine: &str) -> Result<()>;
    async fn stop_and_remove(&self, machine: &str) -> Result<()>;
}

#[derive(Debug, Default)]
struct FakeState {
    captures: Vec<PointId>,
    machine_copies: Vec<(PointId, String)>,
    next_id: u64,
    running: Vec<MachineId>,
    routes: Vec<(String, MachineId)>,
}

/// In-memory cluster for unit tests.
#[derive(Debug, Default, Clone)]
pub struct FakeCluster {
    state: Arc<Mutex<FakeState>>,
}

impl FakeCluster {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn captures(&self) -> Vec<PointId> {
        self.state.lock().unwrap().captures.clone()
    }

    pub fn machine_copies(&self) -> Vec<(PointId, String)> {
        self.state.lock().unwrap().machine_copies.clone()
    }

    pub fn running(&self) -> Vec<MachineId> {
        self.state.lock().unwrap().running.clone()
    }

    pub fn routes(&self) -> Vec<(String, MachineId)> {
        self.state.lock().unwrap().routes.clone()
    }
}

#[async_trait]
impl Cluster for FakeCluster {
    async fn capture(&self, _machine: &str) -> Result<PointId> {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let n = state.next_id;
        let id = format!("pt-{n}");
        state.captures.push(id.clone());
        Ok(id)
    }

    async fn wait_ready(&self, _point: &str) -> Result<()> {
        Ok(())
    }

    async fn start_from_point(&self, point: &str, worker: &str) -> Result<MachineId> {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let n = state.next_id;
        let id = format!("{worker}-m{n}");
        state
            .machine_copies
            .push((point.to_string(), worker.to_string()));
        state.running.push(id.clone());
        Ok(id)
    }

    async fn route_port(&self, port: &str, machine: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .routes
            .push((port.to_string(), machine.to_string()));
        Ok(())
    }

    async fn stop_and_remove(&self, machine: &str) -> Result<()> {
        self.state.lock().unwrap().running.retain(|m| m != machine);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capture_wait_and_start_copy() {
        let cluster = FakeCluster::new();
        let point = cluster.capture("counter").await.unwrap();
        cluster.wait_ready(&point).await.unwrap();
        let copy = cluster.start_from_point(&point, "worker-1").await.unwrap();
        assert_eq!(cluster.captures(), vec!["pt-1".to_string()]);
        assert_eq!(
            cluster.machine_copies(),
            vec![(point, "worker-1".to_string())]
        );
        assert_eq!(cluster.running(), vec![copy]);
    }

    #[tokio::test]
    async fn route_and_retire() {
        let cluster = FakeCluster::new();
        let copy = cluster.start_from_point("pt-1", "worker-1").await.unwrap();
        cluster.route_port("web", &copy).await.unwrap();
        cluster.stop_and_remove(&copy).await.unwrap();
        assert!(cluster.running().is_empty());
        assert_eq!(cluster.routes(), vec![("web".to_string(), copy)]);
    }
}
