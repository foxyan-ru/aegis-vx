use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::{bail, Context, Result};
use async_trait::async_trait;
use tokio::sync::Mutex;

use crate::cluster::{Cluster, MachineId, PointId, StartRequest};
use crate::failover::{PointHistory, PointRecord};
use crate::fence::Fencer;

/// Point-boot attempts allowed in one incident before booting from disks without memory.
pub const MAX_POINT_ATTEMPTS: usize = 3;
/// Consecutive failed probes before a machine is treated as hung.
pub const HANG_PROBE_THRESHOLD: u32 = 3;

/// Checks whether the app inside a machine answers.
#[async_trait]
pub trait Prober: Send + Sync {
    async fn probe(&self, machine: &str) -> bool;
}

/// Where a replacement's traffic should be routed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteSpec {
    pub port: String,
    pub device: String,
    pub guest_port: u16,
}

/// One protected machine and how to replace it.
#[derive(Debug, Clone)]
pub struct GuardSpec {
    pub machine: MachineId,
    pub worker: Option<String>,
    /// Logical name used to build unique names for replacements.
    pub name: String,
    /// Workers in order of preference.
    pub workers: Vec<String>,
    pub networks: Vec<(String, String)>,
    pub routes: Vec<RouteSpec>,
    /// Labels the replacement carries, including the `ha.*` protection labels.
    pub labels: BTreeMap<String, String>,
    /// Healthy points to keep.
    pub keep: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Signal {
    Crash,
    Hang,
    DeadWorker,
}

/// What `tick` did on this interval.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TickOutcome {
    Checkpointed { point: PointId, healthy: bool },
    ProbeFailed { consecutive: u32 },
    Failover(FailoverOutcome),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FailoverReport {
    pub signal: Signal,
    pub old_machine: MachineId,
    pub new_machine: MachineId,
    pub worker: String,
    /// Source point; when `disk_only`, its disks were booted without its memory.
    pub point: PointId,
    pub disk_only: bool,
    pub attempts: usize,
    pub fenced_worker: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FailoverOutcome {
    Replaced(FailoverReport),
    /// The host is healthy or the signal is stale; nothing was done.
    Skipped,
}

#[derive(Debug, Clone)]
struct Incident {
    trouble_seq: u64,
    attempts: usize,
    tried_points: BTreeSet<PointId>,
    last_machine: MachineId,
}

struct GuardState {
    history: PointHistory,
    current_machine: MachineId,
    current_worker: Option<String>,
    consecutive_failures: u32,
    next_replacement: u64,
    incident: Option<Incident>,
}

/// Drives the checkpoint loop and failover for one protected machine.
pub struct MachineGuard {
    spec: GuardSpec,
    cluster: Arc<dyn Cluster>,
    fencer: Arc<dyn Fencer>,
    prober: Arc<dyn Prober>,
    state: Mutex<GuardState>,
}

impl MachineGuard {
    pub fn new(
        spec: GuardSpec,
        cluster: Arc<dyn Cluster>,
        fencer: Arc<dyn Fencer>,
        prober: Arc<dyn Prober>,
    ) -> Self {
        let state = GuardState {
            history: PointHistory::new(),
            current_machine: spec.machine.clone(),
            current_worker: spec.worker.clone(),
            consecutive_failures: 0,
            next_replacement: 1,
            incident: None,
        };
        Self {
            spec,
            cluster,
            fencer,
            prober,
            state: Mutex::new(state),
        }
    }

    pub async fn current_machine(&self) -> MachineId {
        self.state.lock().await.current_machine.clone()
    }

    /// Clears the crash-loop incident once a replacement has proven stable.
    pub async fn mark_stable(&self) {
        self.state.lock().await.incident = None;
    }

    /// One protect-loop interval: check for a dead worker, probe, take a point, or fail over after repeated failures.
    pub async fn tick(&self) -> Result<TickOutcome> {
        let mut state = self.state.lock().await;
        let current = state.current_machine.clone();

        if let Some(worker) = state.current_worker.clone() {
            let dead = self.cluster.dead_nodes().await?;
            if dead.contains(&worker) {
                let outcome = self.failover_locked(&mut state, Signal::DeadWorker).await?;
                return Ok(TickOutcome::Failover(outcome));
            }
        }

        if self.prober.probe(&current).await {
            state.consecutive_failures = 0;
            let point = self.cluster.capture(&current).await?;
            if let Err(err) = self.cluster.wait_ready(&point).await {
                state.history.record(point, false);
                self.prune(&mut state).await;
                return Err(err);
            }
            let healthy = self.prober.probe(&current).await;
            state.history.record(point.clone(), healthy);
            self.prune(&mut state).await;
            return Ok(TickOutcome::Checkpointed { point, healthy });
        }

        state.consecutive_failures += 1;
        let consecutive = state.consecutive_failures;
        if consecutive < HANG_PROBE_THRESHOLD {
            return Ok(TickOutcome::ProbeFailed { consecutive });
        }
        state.consecutive_failures = 0;

        // Save a hang point for forensics; it is never used for recovery.
        if let Ok(point) = self.cluster.capture(&current).await {
            if let Err(err) = self.cluster.wait_ready(&point).await {
                tracing::warn!(point = %point, error = %err, "hang point did not become ready");
            }
            tracing::info!(point = %point, "hang point saved");
        }

        let outcome = self.failover_locked(&mut state, Signal::Hang).await?;
        Ok(TickOutcome::Failover(outcome))
    }

    /// Replace the current machine after a crash, a hang or a dead worker.
    pub async fn failover(&self, signal: Signal) -> Result<FailoverOutcome> {
        let mut state = self.state.lock().await;
        self.failover_locked(&mut state, signal).await
    }

    /// Handle a crash report for `machine_id`: save a forensic crash point, then replace the machine.
    pub async fn crash(&self, machine_id: &str) -> Result<FailoverOutcome> {
        let mut state = self.state.lock().await;
        if state.current_machine != machine_id {
            return Ok(FailoverOutcome::Skipped);
        }
        let current = state.current_machine.clone();

        // The crash point is forensic only: it is never used as a recovery source.
        match self.cluster.capture(&current).await {
            Ok(point) => match self.cluster.wait_ready(&point).await {
                Ok(()) => tracing::info!(point = %point, "crash point ready"),
                Err(err) => {
                    tracing::warn!(point = %point, error = %err, "crash point did not become ready");
                }
            },
            Err(err) => {
                tracing::warn!(machine = %current, error = %err, "failed to capture crash point");
            }
        }

        self.failover_locked(&mut state, Signal::Crash).await
    }

    async fn prune(&self, state: &mut GuardState) {
        for point in state.history.prune_targets(self.spec.keep) {
            match self.cluster.remove_point(&point).await {
                Ok(()) => state.history.forget(&point),
                Err(err) => {
                    tracing::warn!(point = %point, error = %err, "failed to remove old point");
                }
            }
        }
    }

    fn replacement_name(&self, state: &mut GuardState) -> String {
        let name = format!("{}-r{}", self.spec.name, state.next_replacement);
        state.next_replacement += 1;
        name
    }

    async fn cleanup_failed(&self, machine: &str) {
        if let Err(err) = self.cluster.stop_and_remove(machine).await {
            tracing::warn!(machine = %machine, error = %err, "failed to remove failed replacement");
        }
    }

    /// Copy the point's disks, start a replacement, probe it, route traffic and retire the old machine.
    async fn try_start(
        &self,
        point: &str,
        memory: bool,
        worker: &str,
        name: &str,
        old_machine: &str,
    ) -> Result<MachineId> {
        let request = StartRequest {
            point: point.to_string(),
            memory,
            worker: worker.to_string(),
            name: name.to_string(),
            networks: self.spec.networks.clone(),
            labels: self.spec.labels.clone(),
        };
        let new_machine = self
            .cluster
            .start_from_point(&request)
            .await
            .with_context(|| format!("starting replacement from point {point}"))?;

        if !self.prober.probe(&new_machine).await {
            self.cleanup_failed(&new_machine).await;
            bail!("replacement {new_machine} did not pass its probe");
        }

        for route in &self.spec.routes {
            let target = format!("{new_machine}:{}:{}", route.device, route.guest_port);
            if let Err(err) = self.cluster.route_port(&route.port, &target).await {
                self.cleanup_failed(&new_machine).await;
                return Err(err.context(format!("routing port {} to {target}", route.port)));
            }
        }

        if let Err(err) = self.cluster.stop_and_remove(old_machine).await {
            tracing::warn!(machine = %old_machine, error = %err, "failed to retire old machine");
        }
        Ok(new_machine)
    }

    async fn failover_locked(
        &self,
        state: &mut GuardState,
        signal: Signal,
    ) -> Result<FailoverOutcome> {
        let old_machine = state.current_machine.clone();
        let dead = self.cluster.dead_nodes().await?;

        let fenced_worker = if signal == Signal::DeadWorker {
            let worker = state
                .current_worker
                .clone()
                .context("dead-worker failover needs the current worker name")?;
            if !dead.contains(&worker) {
                return Ok(FailoverOutcome::Skipped);
            }
            // The worker is only fenced when its machine is really unreachable.
            if self.prober.probe(&old_machine).await {
                return Ok(FailoverOutcome::Skipped);
            }
            self.fencer
                .fence(&worker)
                .await
                .with_context(|| format!("fencing worker {worker}"))?;
            Some(worker)
        } else {
            None
        };

        let current_worker = state.current_worker.clone().unwrap_or_default();
        let worker = choose_worker(&self.spec.workers, &dead, &current_worker)
            .context("no healthy worker available for the replacement")?;

        let mut incident = match state.incident.take() {
            Some(incident) if incident.last_machine == old_machine => incident,
            _ => Incident {
                trouble_seq: state.history.current_seq(),
                attempts: 0,
                tried_points: BTreeSet::new(),
                last_machine: old_machine.clone(),
            },
        };

        let candidates: Vec<PointRecord> = state
            .history
            .candidates(incident.trouble_seq)
            .into_iter()
            .filter(|point| !incident.tried_points.contains(&point.id))
            .cloned()
            .collect();

        for point in candidates {
            if incident.attempts >= MAX_POINT_ATTEMPTS {
                break;
            }
            incident.attempts += 1;
            let name = self.replacement_name(state);
            match self
                .try_start(&point.id, true, &worker, &name, &old_machine)
                .await
            {
                Ok(new_machine) => {
                    incident.tried_points.insert(point.id.clone());
                    return Ok(commit(
                        state,
                        incident,
                        signal,
                        old_machine.clone(),
                        new_machine,
                        worker.clone(),
                        point.id,
                        false,
                        fenced_worker.clone(),
                    ));
                }
                Err(err) => {
                    tracing::warn!(point = %point.id, error = %err, "replacement from point failed");
                    incident.tried_points.insert(point.id.clone());
                    state.history.mark_unhealthy(&point.id);
                }
            }
        }

        if incident.attempts == 0 {
            bail!("no healthy point to start from");
        }

        // After three point tries (or a failed incident), boot from disks without memory.
        let source = state
            .history
            .newest_healthy(incident.trouble_seq)
            .or_else(|| {
                state
                    .history
                    .points()
                    .iter()
                    .filter(|point| point.seq <= incident.trouble_seq)
                    .max_by_key(|point| point.seq)
            })
            .cloned()
            .context("no point to copy disks from")?;

        incident.attempts += 1;
        let name = self.replacement_name(state);
        match self
            .try_start(&source.id, false, &worker, &name, &old_machine)
            .await
        {
            Ok(new_machine) => Ok(commit(
                state,
                incident,
                signal,
                old_machine,
                new_machine,
                worker,
                source.id,
                true,
                fenced_worker,
            )),
            Err(err) => {
                state.incident = Some(incident);
                Err(err.context("disk-only replacement failed"))
            }
        }
    }
}

fn choose_worker(workers: &[String], dead: &[String], current: &str) -> Option<String> {
    let alive: Vec<&String> = workers
        .iter()
        .filter(|worker| !dead.contains(worker))
        .collect();
    alive
        .iter()
        .find(|worker| worker.as_str() != current)
        .or_else(|| alive.first())
        .map(|worker| worker.as_str().to_string())
}

#[allow(clippy::too_many_arguments)]
fn commit(
    state: &mut GuardState,
    mut incident: Incident,
    signal: Signal,
    old_machine: MachineId,
    new_machine: MachineId,
    worker: String,
    point: PointId,
    disk_only: bool,
    fenced_worker: Option<String>,
) -> FailoverOutcome {
    let attempts = incident.attempts;
    incident.last_machine = new_machine.clone();
    state.incident = Some(incident);
    state.current_machine = new_machine.clone();
    state.current_worker = Some(worker.clone());
    state.consecutive_failures = 0;
    FailoverOutcome::Replaced(FailoverReport {
        signal,
        old_machine,
        new_machine,
        worker,
        point,
        disk_only,
        attempts,
        fenced_worker,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Mutex as StdMutex;

    use super::*;
    use crate::cluster::FakeCluster;

    #[derive(Default)]
    struct RecordingFencer {
        workers: StdMutex<Vec<String>>,
    }

    #[async_trait]
    impl Fencer for RecordingFencer {
        async fn fence(&self, worker: &str) -> Result<()> {
            self.workers.lock().unwrap().push(worker.to_string());
            Ok(())
        }
    }

    struct FailingFencer;

    #[async_trait]
    impl Fencer for FailingFencer {
        async fn fence(&self, worker: &str) -> Result<()> {
            Err(anyhow::anyhow!("fence refused for {worker}"))
        }
    }

    /// Healthy unless listed in `unhealthy`; `fail_next_new` makes the next N unseen machines fail once.
    #[derive(Default)]
    struct FakeProber {
        unhealthy: StdMutex<HashSet<String>>,
        seen: StdMutex<HashSet<String>>,
        fail_next_new: StdMutex<usize>,
    }

    impl FakeProber {
        fn fail(&self, machine: &str) {
            self.unhealthy.lock().unwrap().insert(machine.to_string());
        }

        fn fail_next_new(&self, count: usize) {
            *self.fail_next_new.lock().unwrap() = count;
        }
    }

    #[async_trait]
    impl Prober for FakeProber {
        async fn probe(&self, machine: &str) -> bool {
            if self.unhealthy.lock().unwrap().contains(machine) {
                return false;
            }
            let mut seen = self.seen.lock().unwrap();
            if !seen.contains(machine) {
                let mut failing = self.fail_next_new.lock().unwrap();
                if *failing > 0 {
                    *failing -= 1;
                    seen.insert(machine.to_string());
                    return false;
                }
                seen.insert(machine.to_string());
            }
            true
        }
    }

    struct Harness {
        cluster: Arc<FakeCluster>,
        fencer: Arc<RecordingFencer>,
        prober: Arc<FakeProber>,
        guard: Arc<MachineGuard>,
    }

    fn spec() -> GuardSpec {
        GuardSpec {
            machine: "mch_old".to_string(),
            worker: Some("worker-0".to_string()),
            name: "counter".to_string(),
            workers: vec!["worker-0".to_string(), "worker-1".to_string()],
            networks: vec![("eth0".to_string(), "net_1".to_string())],
            routes: vec![RouteSpec {
                port: "prt_1".to_string(),
                device: "eth0".to_string(),
                guest_port: 8080,
            }],
            labels: BTreeMap::from([
                ("ha".to_string(), "true".to_string()),
                ("ha.keep".to_string(), "3".to_string()),
            ]),
            keep: 3,
        }
    }

    fn harness() -> Harness {
        let cluster = Arc::new(FakeCluster::new());
        let fencer = Arc::new(RecordingFencer::default());
        let prober = Arc::new(FakeProber::default());
        let guard = Arc::new(MachineGuard::new(
            spec(),
            cluster.clone(),
            fencer.clone(),
            prober.clone(),
        ));
        Harness {
            cluster,
            fencer,
            prober,
            guard,
        }
    }

    fn replaced(outcome: FailoverOutcome) -> FailoverReport {
        match outcome {
            FailoverOutcome::Replaced(report) => report,
            other => panic!("expected replacement, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn healthy_ticks_checkpoint_and_prune() {
        let h = harness();
        for n in 1..=3 {
            let outcome = h.guard.tick().await.unwrap();
            assert_eq!(
                outcome,
                TickOutcome::Checkpointed {
                    point: format!("pnt-{n}"),
                    healthy: true
                }
            );
        }
        assert!(h.cluster.removed_points().is_empty());

        let fourth = h.guard.tick().await.unwrap();
        assert_eq!(
            fourth,
            TickOutcome::Checkpointed {
                point: "pnt-4".to_string(),
                healthy: true
            }
        );
        assert_eq!(h.cluster.removed_points(), vec!["pnt-1".to_string()]);
    }

    #[tokio::test]
    async fn three_failed_probes_save_hang_point_and_fail_over() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.prober.fail("mch_old");

        assert_eq!(
            h.guard.tick().await.unwrap(),
            TickOutcome::ProbeFailed { consecutive: 1 }
        );
        assert_eq!(
            h.guard.tick().await.unwrap(),
            TickOutcome::ProbeFailed { consecutive: 2 }
        );

        match h.guard.tick().await.unwrap() {
            TickOutcome::Failover(outcome) => {
                let report = replaced(outcome);
                assert_eq!(report.signal, Signal::Hang);
                assert_eq!(report.old_machine, "mch_old");
                assert_eq!(report.new_machine, "worker-1-m3");
                assert_eq!(report.worker, "worker-1");
                assert_eq!(report.point, "pnt-1");
                assert!(!report.disk_only);
                assert_eq!(report.attempts, 1);
                assert_eq!(report.fenced_worker, None);
            }
            other => panic!("expected failover, got {other:?}"),
        }

        assert_eq!(h.cluster.running(), vec!["worker-1-m3".to_string()]);
        assert_eq!(
            h.cluster.routes(),
            vec![(
                "prt_1".to_string(),
                "worker-1-m3:eth0:8080".to_string()
            )]
        );
        let starts = h.cluster.starts();
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].point, "pnt-1");
        assert!(starts[0].memory);
        assert_eq!(starts[0].name, "counter-r1");
        assert_eq!(starts[0].labels.get("ha").map(String::as_str), Some("true"));
    }

    #[tokio::test]
    async fn dead_worker_fences_then_replaces() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.prober.fail("mch_old");
        h.cluster.kill_node("worker-0");

        let report = replaced(h.guard.failover(Signal::DeadWorker).await.unwrap());
        assert_eq!(report.signal, Signal::DeadWorker);
        assert_eq!(report.worker, "worker-1");
        assert_eq!(report.new_machine, "worker-1-m2");
        assert_eq!(report.point, "pnt-1");
        assert_eq!(report.fenced_worker.as_deref(), Some("worker-0"));
        assert_eq!(*h.fencer.workers.lock().unwrap(), vec!["worker-0".to_string()]);
        assert_eq!(h.cluster.running(), vec!["worker-1-m2".to_string()]);
    }

    #[tokio::test]
    async fn failed_replacement_falls_back_to_older_point() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.guard.tick().await.unwrap();
        h.prober.fail("mch_old");
        h.prober.fail_next_new(1);

        let report = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert_eq!(report.point, "pnt-1");
        assert_eq!(report.new_machine, "worker-1-m4");
        assert_eq!(report.attempts, 2);
        assert!(!report.disk_only);

        let starts = h.cluster.starts();
        assert_eq!(starts.len(), 2);
        assert_eq!(
            starts.iter().map(|start| start.point.as_str()).collect::<Vec<_>>(),
            vec!["pnt-2", "pnt-1"]
        );
        assert!(starts.iter().all(|start| start.memory));
        assert_eq!(h.cluster.running(), vec!["worker-1-m4".to_string()]);
        assert_eq!(
            h.cluster.routes(),
            vec![(
                "prt_1".to_string(),
                "worker-1-m4:eth0:8080".to_string()
            )]
        );
    }

    #[tokio::test]
    async fn no_healthy_point_fails_without_starting() {
        let h = harness();
        h.prober.fail("mch_old");

        let err = h.guard.failover(Signal::Crash).await.unwrap_err();
        assert!(err.to_string().contains("no healthy point"));
        assert!(h.cluster.starts().is_empty());
        assert!(h.cluster.running().is_empty());
    }

    #[tokio::test]
    async fn after_three_point_tries_boots_from_disk_only() {
        let h = harness();
        for _ in 0..3 {
            h.guard.tick().await.unwrap();
        }
        h.prober.fail("mch_old");
        h.prober.fail_next_new(3);

        let report = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert!(report.disk_only);
        assert_eq!(report.point, "pnt-3");
        assert_eq!(report.attempts, 4);

        let starts = h.cluster.starts();
        assert_eq!(starts.len(), 4);
        assert_eq!(
            starts.iter().map(|start| start.memory).collect::<Vec<_>>(),
            vec![true, true, true, false]
        );
        assert_eq!(
            starts.iter().map(|start| start.point.as_str()).collect::<Vec<_>>(),
            vec!["pnt-3", "pnt-2", "pnt-1", "pnt-3"]
        );
        assert_eq!(h.cluster.running(), vec![report.new_machine.clone()]);
    }

    #[tokio::test]
    async fn rapid_failures_continue_the_same_incident() {
        let h = harness();
        for _ in 0..3 {
            h.guard.tick().await.unwrap();
        }
        h.prober.fail("mch_old");

        let first = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert_eq!(first.point, "pnt-3");
        assert_eq!(first.attempts, 1);

        h.prober.fail(&first.new_machine);
        let second = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert_eq!(second.point, "pnt-2");
        assert_eq!(second.attempts, 2);

        h.prober.fail(&second.new_machine);
        let third = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert_eq!(third.point, "pnt-1");
        assert_eq!(third.attempts, 3);

        h.prober.fail(&third.new_machine);
        let fourth = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert!(fourth.disk_only);
        assert_eq!(fourth.point, "pnt-3");
        assert_eq!(fourth.attempts, 4);

        // Once stable, the incident is forgotten and the newest point is used again.
        h.guard.mark_stable().await;
        h.prober.fail(&fourth.new_machine);
        let after = replaced(h.guard.failover(Signal::Crash).await.unwrap());
        assert!(!after.disk_only);
        assert_eq!(after.point, "pnt-3");
        assert_eq!(after.attempts, 1);
    }

    #[tokio::test]
    async fn concurrent_signals_replace_once() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.prober.fail("mch_old");
        h.cluster.kill_node("worker-0");

        let (crash, dead) = tokio::join!(
            h.guard.failover(Signal::Crash),
            h.guard.failover(Signal::DeadWorker)
        );
        let outcomes = [crash.unwrap(), dead.unwrap()];
        let replaced_count = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, FailoverOutcome::Replaced(_)))
            .count();
        let skipped_count = outcomes
            .iter()
            .filter(|outcome| matches!(outcome, FailoverOutcome::Skipped))
            .count();

        assert_eq!((replaced_count, skipped_count), (1, 1));
        assert_eq!(h.cluster.starts().len(), 1);
        assert_eq!(h.cluster.running().len(), 1);
        assert_eq!(h.guard.current_machine().await, h.cluster.running()[0]);
    }

    #[tokio::test]
    async fn stale_dead_worker_signal_is_skipped() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.prober.fail("mch_old");

        let outcome = h.guard.failover(Signal::DeadWorker).await.unwrap();
        assert_eq!(outcome, FailoverOutcome::Skipped);
        assert!(h.fencer.workers.lock().unwrap().is_empty());
        assert!(h.cluster.starts().is_empty());
    }

    #[tokio::test]
    async fn dead_worker_with_reachable_app_is_not_fenced_or_replaced() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.cluster.kill_node("worker-0");

        let outcome = h.guard.failover(Signal::DeadWorker).await.unwrap();
        assert_eq!(outcome, FailoverOutcome::Skipped);
        assert!(h.fencer.workers.lock().unwrap().is_empty());
        assert!(h.cluster.starts().is_empty());
    }

    #[tokio::test]
    async fn crash_saves_forensic_point_before_replacing() {
        let h = harness();
        h.guard.tick().await.unwrap();

        let report = replaced(h.guard.crash("mch_old").await.unwrap());
        assert_eq!(report.signal, Signal::Crash);
        assert_eq!(h.cluster.captures(), vec!["pnt-1", "pnt-2"]);
        assert_eq!(report.point, "pnt-1");
        assert_eq!(report.new_machine, "worker-1-m3");
        assert_eq!(h.cluster.starts().len(), 1);
        assert_eq!(h.guard.current_machine().await, "worker-1-m3");
    }

    #[tokio::test]
    async fn stale_crash_report_is_ignored() {
        let h = harness();
        h.guard.tick().await.unwrap();

        let outcome = h.guard.crash("mch_other").await.unwrap();
        assert_eq!(outcome, FailoverOutcome::Skipped);
        assert_eq!(h.cluster.captures(), vec!["pnt-1"]);
        assert!(h.cluster.starts().is_empty());
    }

    #[tokio::test]
    async fn dead_worker_failover_stops_when_fencing_fails() {
        let cluster = Arc::new(FakeCluster::new());
        let prober = Arc::new(FakeProber::default());
        let fencer: Arc<dyn Fencer> = Arc::new(FailingFencer);
        let guard = MachineGuard::new(spec(), cluster.clone(), fencer, prober.clone());
        guard.tick().await.unwrap();
        prober.fail("mch_old");
        cluster.kill_node("worker-0");

        let error = guard.failover(Signal::DeadWorker).await.unwrap_err();
        assert!(error.to_string().contains("fencing worker worker-0"));
        assert!(cluster.starts().is_empty());
        assert_eq!(guard.current_machine().await, "mch_old");
    }

    #[tokio::test]
    async fn tick_detects_dead_worker_and_fences() {
        let h = harness();
        h.guard.tick().await.unwrap();
        h.prober.fail("mch_old");
        h.cluster.kill_node("worker-0");

        let report = replaced(match h.guard.tick().await.unwrap() {
            TickOutcome::Failover(outcome) => outcome,
            other => panic!("expected failover, got {other:?}"),
        });
        assert_eq!(report.signal, Signal::DeadWorker);
        assert_eq!(report.worker, "worker-1");
        assert_eq!(report.new_machine, "worker-1-m2");
        assert_eq!(report.point, "pnt-1");
        assert_eq!(report.fenced_worker.as_deref(), Some("worker-0"));
        assert_eq!(*h.fencer.workers.lock().unwrap(), vec!["worker-0".to_string()]);
        assert_eq!(h.cluster.running(), vec!["worker-1-m2".to_string()]);
    }
}
