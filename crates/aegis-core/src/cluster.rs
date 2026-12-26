use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use anyhow::{bail, Result};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

pub type MachineId = String;
pub type PointId = String;
pub type DiskId = String;

/// One disk of a point, by the name the machine's devices use (`boot`, ...).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PointDisk {
    pub name: String,
    pub disk: DiskId,
}

/// What a replacement machine needs that a point does not carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartRequest {
    /// Point whose disks are copied for the replacement.
    pub point: PointId,
    /// Restore the point's memory too (`--point`); false boots from the copied disks only.
    pub memory: bool,
    pub worker: String,
    pub name: String,
    /// (device name, network id) pairs, such as ("eth0", "net_...").
    pub networks: Vec<(String, String)>,
    /// Labels copied from the protected machine so replacements stay protected.
    pub labels: BTreeMap<String, String>,
}

/// A machine as listed by the cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineInfo {
    pub id: MachineId,
    pub name: String,
    pub phase: String,
    pub worker: Option<String>,
    pub labels: BTreeMap<String, String>,
}

/// Everything the daemon needs from virtax, behind one trait.
/// The real implementation shells out to `vx ... --json`; tests use `FakeCluster`.
#[async_trait]
pub trait Cluster: Send + Sync {
    async fn confirm_placement(&self, machine: &str, worker: &str) -> Result<()>;
    async fn alive(&self, worker: &str) -> Result<bool>;
    async fn stop(&self, machine: &str) -> Result<()>;
    async fn route_target(&self, port: &str) -> Result<String>;
    async fn capture(&self, machine: &str) -> Result<PointId>;
    async fn wait_ready(&self, point: &str) -> Result<()>;
    async fn point_disks(&self, point: &str) -> Result<Vec<PointDisk>>;
    async fn copy_disk(&self, disk: &str, name: &str) -> Result<DiskId>;
    /// Copies are made under the operation label before a machine can be submitted.
    async fn prepare_start(&self, request: &StartRequest) -> Result<Vec<PointDisk>>;
    async fn start_prepared(
        &self,
        request: &StartRequest,
        disks: &[PointDisk],
    ) -> Result<MachineId>;
    /// Success must rule out a delayed create with the previous boot disk.
    async fn discard_start(
        &self,
        request: &StartRequest,
        disks: Option<&[PointDisk]>,
    ) -> Result<()>;
    async fn start_from_point(&self, request: &StartRequest) -> Result<MachineId> {
        let copies = self.prepare_start(request).await?;
        self.start_prepared(request, &copies).await
    }
    async fn route_port(&self, port: &str, target: &str) -> Result<()>;
    async fn stop_and_remove(&self, machine: &str) -> Result<()>;
    async fn remove_point(&self, point: &str) -> Result<()>;
    async fn list_machines(&self, label: Option<(&str, &str)>) -> Result<Vec<MachineInfo>>;
    async fn dead_nodes(&self) -> Result<Vec<String>>;
}

#[derive(Debug, Default)]
struct FakeState {
    captures: Vec<PointId>,
    points: Vec<(PointId, Vec<PointDisk>)>,
    disk_copies: Vec<(DiskId, String)>,
    starts: Vec<StartRequest>,
    next_id: u64,
    running: Vec<MachineId>,
    routes: Vec<(String, String)>,
    removed_points: Vec<PointId>,
    machines: Vec<MachineInfo>,
    dead: Vec<String>,
    route_error: bool,
    lost_reply: bool,
    pub stop_error: bool,
    #[cfg(test)]
    fail_capture: bool,
    #[cfg(test)]
    fail_wait: bool,
    #[cfg(test)]
    stops: usize,
    #[cfg(test)]
    reject_starts: usize,
    #[cfg(test)]
    deletions: Vec<String>,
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

    #[cfg(test)]
    pub(crate) fn fail_next_capture(&self) {
        self.state.lock().unwrap().fail_capture = true;
    }
    #[cfg(test)]
    pub(crate) fn fail_next_wait(&self) {
        self.state.lock().unwrap().fail_wait = true;
    }
    #[cfg(test)]
    pub(crate) fn stops(&self) -> usize {
        self.state.lock().unwrap().stops
    }

    #[cfg(test)]
    pub(crate) fn reject_starts(&self, n: usize) {
        self.state.lock().unwrap().reject_starts = n;
    }
    #[cfg(test)]
    pub(crate) fn deletions(&self) -> Vec<String> {
        self.state.lock().unwrap().deletions.clone()
    }
    #[cfg(test)]
    pub(crate) fn rejoin(&self, worker: &str) {
        self.state.lock().unwrap().dead.retain(|w| w != worker);
    }
    pub fn with_dead_node(self, node: &str) -> Self {
        self.state.lock().unwrap().dead.push(node.to_string());
        self
    }

    pub fn lose_create_reply(&self) {
        self.state.lock().unwrap().lost_reply = true;
    }
    pub fn route_failure(&self, value: bool) {
        self.state.lock().unwrap().route_error = value;
    }
    pub fn stop_failure(&self, value: bool) {
        self.state.lock().unwrap().stop_error = value;
    }
    pub fn kill_node(&self, node: &str) {
        self.state.lock().unwrap().dead.push(node.to_string());
    }

    pub fn with_machine(self, machine: MachineInfo) -> Self {
        self.state.lock().unwrap().machines.push(machine);
        self
    }

    pub fn captures(&self) -> Vec<PointId> {
        self.state.lock().unwrap().captures.clone()
    }

    pub fn disk_copies(&self) -> Vec<(DiskId, String)> {
        self.state.lock().unwrap().disk_copies.clone()
    }

    pub fn starts(&self) -> Vec<StartRequest> {
        self.state.lock().unwrap().starts.clone()
    }

    pub fn running(&self) -> Vec<MachineId> {
        self.state.lock().unwrap().running.clone()
    }

    pub fn routes(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().routes.clone()
    }

    pub fn removed_points(&self) -> Vec<PointId> {
        self.state.lock().unwrap().removed_points.clone()
    }
}

#[async_trait]
impl Cluster for FakeCluster {
    async fn confirm_placement(&self, _machine: &str, _worker: &str) -> Result<()> {
        Ok(())
    }
    async fn alive(&self, worker: &str) -> Result<bool> {
        Ok(!self.dead_nodes().await?.iter().any(|w| w == worker))
    }
    async fn stop(&self, machine: &str) -> Result<()> {
        #[cfg(test)]
        {
            self.state.lock().unwrap().stops += 1;
        }
        if self.state.lock().unwrap().stop_error {
            bail!("unconfirmed stop")
        }
        self.state.lock().unwrap().running.retain(|m| m != machine);
        Ok(())
    }
    async fn route_target(&self, port: &str) -> Result<String> {
        Ok(self
            .routes()
            .into_iter()
            .rev()
            .find(|r| r.0 == port)
            .map(|r| r.1)
            .unwrap_or_else(|| "mch_old:eth0:8080".into()))
    }
    async fn capture(&self, _machine: &str) -> Result<PointId> {
        let mut state = self.state.lock().unwrap();
        #[cfg(test)]
        if std::mem::take(&mut state.fail_capture) {
            bail!("injected capture failure");
        }
        state.next_id += 1;
        let n = state.next_id;
        let id = format!("pnt-{n}");
        state.captures.push(id.clone());
        state.points.push((
            id.clone(),
            vec![PointDisk {
                name: "boot".to_string(),
                disk: format!("dsk-src-{n}"),
            }],
        ));
        Ok(id)
    }

    async fn wait_ready(&self, _point: &str) -> Result<()> {
        #[cfg(test)]
        if std::mem::take(&mut self.state.lock().unwrap().fail_wait) {
            bail!("injected readiness failure");
        }
        Ok(())
    }

    async fn point_disks(&self, point: &str) -> Result<Vec<PointDisk>> {
        let state = self.state.lock().unwrap();
        match state.points.iter().find(|(id, _)| id == point) {
            Some((_, disks)) => Ok(disks.clone()),
            None => bail!("no such point: {point}"),
        }
    }

    async fn copy_disk(&self, disk: &str, name: &str) -> Result<DiskId> {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let n = state.next_id;
        state.disk_copies.push((disk.to_string(), name.to_string()));
        Ok(format!("dsk-copy-{n}"))
    }

    async fn prepare_start(&self, _: &StartRequest) -> Result<Vec<PointDisk>> {
        Ok(vec![])
    }
    async fn discard_start(&self, _: &StartRequest, _: Option<&[PointDisk]>) -> Result<()> {
        Ok(())
    }
    async fn start_prepared(&self, request: &StartRequest, _: &[PointDisk]) -> Result<MachineId> {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let n = state.next_id;
        let id = format!("{}-m{n}", request.worker);
        state.starts.push(request.clone());
        #[cfg(test)]
        if state.reject_starts > 0 {
            state.reject_starts -= 1;
            bail!("injected rejected start");
        }
        state.running.push(id.clone());
        state.machines.push(MachineInfo {
            id: id.clone(),
            name: request.name.clone(),
            phase: "running".into(),
            worker: Some(request.worker.clone()),
            labels: request.labels.clone(),
        });
        if std::mem::take(&mut state.lost_reply) {
            bail!("lost reply")
        }
        Ok(id)
    }

    async fn route_port(&self, port: &str, target: &str) -> Result<()> {
        if self.state.lock().unwrap().route_error {
            bail!("route error");
        }
        self.state
            .lock()
            .unwrap()
            .routes
            .push((port.to_string(), target.to_string()));
        Ok(())
    }

    async fn stop_and_remove(&self, machine: &str) -> Result<()> {
        #[cfg(test)]
        self.state.lock().unwrap().deletions.push(machine.into());
        self.state.lock().unwrap().running.retain(|m| m != machine);
        Ok(())
    }

    async fn remove_point(&self, point: &str) -> Result<()> {
        self.state
            .lock()
            .unwrap()
            .removed_points
            .push(point.to_string());
        Ok(())
    }

    async fn list_machines(&self, label: Option<(&str, &str)>) -> Result<Vec<MachineInfo>> {
        let state = self.state.lock().unwrap();
        Ok(state
            .machines
            .iter()
            .filter(|machine| match label {
                Some((key, value)) => machine.labels.get(key).map(String::as_str) == Some(value),
                None => true,
            })
            .cloned()
            .collect())
    }

    async fn dead_nodes(&self) -> Result<Vec<String>> {
        Ok(self.state.lock().unwrap().dead.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn machine(id: &str, labels: &[(&str, &str)]) -> MachineInfo {
        MachineInfo {
            id: id.to_string(),
            name: id.to_string(),
            phase: "running".to_string(),
            worker: Some("worker-0".to_string()),
            labels: labels
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        }
    }

    #[tokio::test]
    async fn capture_wait_and_start_copy() {
        let cluster = FakeCluster::new();
        let point = cluster.capture("counter").await.unwrap();
        cluster.wait_ready(&point).await.unwrap();

        let disks = cluster.point_disks(&point).await.unwrap();
        assert_eq!(disks.len(), 1);
        let copy = cluster
            .copy_disk(&disks[0].disk, "counter-2-boot")
            .await
            .unwrap();

        let request = StartRequest {
            point: point.clone(),
            memory: true,
            worker: "worker-1".to_string(),
            name: "counter-2".to_string(),
            networks: vec![("eth0".to_string(), "net_1".to_string())],
            labels: BTreeMap::from([("ha".to_string(), "true".to_string())]),
        };
        let started = cluster.start_from_point(&request).await.unwrap();

        assert_eq!(cluster.captures(), vec![point]);
        assert_eq!(
            cluster.disk_copies(),
            vec![("dsk-src-1".to_string(), "counter-2-boot".to_string())]
        );
        assert!(copy.starts_with("dsk-copy-"));
        assert_eq!(cluster.starts(), vec![request]);
        assert_eq!(cluster.running(), vec![started]);
    }

    #[tokio::test]
    async fn route_and_retire() {
        let cluster = FakeCluster::new();
        let request = StartRequest {
            point: "pnt-1".to_string(),
            memory: true,
            worker: "worker-1".to_string(),
            name: "counter-2".to_string(),
            networks: vec![],
            labels: BTreeMap::new(),
        };
        let copy = cluster.start_from_point(&request).await.unwrap();
        cluster
            .route_port("prt-1", &format!("{copy}:eth0:8080"))
            .await
            .unwrap();
        cluster.stop_and_remove(&copy).await.unwrap();
        assert!(cluster.running().is_empty());
        assert_eq!(
            cluster.routes(),
            vec![("prt-1".to_string(), format!("{copy}:eth0:8080")),]
        );
    }

    #[tokio::test]
    async fn prunes_points_and_lists_by_label() {
        let cluster = FakeCluster::new()
            .with_machine(machine("mch-1", &[("ha", "true")]))
            .with_machine(machine("mch-2", &[("ha", "false")]))
            .with_dead_node("worker-1");

        let protected = cluster.list_machines(Some(("ha", "true"))).await.unwrap();
        assert_eq!(protected.len(), 1);
        assert_eq!(protected[0].id, "mch-1");
        assert_eq!(cluster.list_machines(None).await.unwrap().len(), 2);
        assert_eq!(cluster.dead_nodes().await.unwrap(), vec!["worker-1"]);

        let point = cluster.capture("mch-1").await.unwrap();
        cluster.remove_point(&point).await.unwrap();
        assert_eq!(cluster.removed_points(), vec![point]);
    }
}
