# Aegis-VX

A Rust controller that restores a [Virtax](https://virtax.dev) microVM from a checkpoint and moves its existing ingress port to the replacement. The demo application keeps a counter entirely in RAM. A fresh process can pass a health check while returning zero, so the controller can also check the recovered value before sending traffic to it.

**Tested on AWS EC2 with Virtax 0.1.21.** In one live crash trial, the replacement on the other worker restored the in-memory counter to **42**. The next increment through the same public port returned **43**. See the [seven reported results](#aws-test-results) and the [EC2 and S3 setup](deploy/AWS.md).

**Experimental.** One controller manages one workload and one TCP port. The default lab runs inside an isolated container. A live controller can stop machines and delete their disks. If forensic capture fails, the controller [preserves the last good checkpoint](VALIDATION.md#capture-failure-regression) and holds the original machine for operator review. See the [journal upgrade notes](DESIGN.md#journal-upgrade) before deployment.

Live campaign evidence: [TEST_REPORT.md](TEST_REPORT.md), [BENCHMARK_RESULTS.md](BENCHMARK_RESULTS.md), [RECOVERY_EVIDENCE.md](RECOVERY_EVIDENCE.md), and [evidence/README.md](evidence/README.md).

## Try it with Docker

From the repository root, use Docker with BuildKit and Linux containers. The build downloads Rust dependencies. The test runs without network access outside the container, cloud credentials, KVM, published ports or host mounts.

```sh
docker build -f deploy/Dockerfile.lab -t aegis-vx:lab .
docker run --rm --network none --read-only --tmpfs /tmp:rw,exec,nosuid,nodev,size=32m --cap-drop=ALL --security-opt no-new-privileges aegis-vx:lab
```

1. The [recorder test](tests/recorder.py) launches the real counter and guest agent, issues 32 increments and checks that sampled events reached the recorder.
2. The [restart test](tests/restart.py) runs the real controller against a simulated Virtax CLI. The simulator applies a route change and deliberately loses the reply. The controller restarts with the same journal and reads back the route before retiring the old machine.

Expect a route error during the second test, then `PASS — one copy, one candidate, one route change, verified before retirement` and a zero exit code. The second restart scenario injects a failed forensic capture, a reset to zero and three unsuccessful source stops. Expect `PASS — preserved 37 across failed capture, source reset and restarts`. Two more scenarios exercise a lost disk copy response, a rejected create and a committed machine temporarily missing from the listing. The simulator supplies the counter value. Real memory restoration requires Virtax.

[Local Linux and VPS instructions](deploy/LAB.md) · [Real Virtax lab](deploy/VIRTAX.md) · [AWS lab](deploy/AWS.md) · [Evidence and open tests](VALIDATION.md) · [Recovery design](DESIGN.md)

## How recovery works

```text
                      guest crash report
guest agent ──▶ worker trigger ──▶ guardiand ──▶ local journal
                                      │
                        vx CLI and guest tunnels
                                      │
client ──▶ same ingress port ──┬─▶ original VM       (before)
                              └─▶ replacement VM    (after)
```

- **Capture.** A healthy workload accumulates ready checkpoints. With `ha.counter=true` the controller reads the counter directly before and after capture. If both reads equal 37, it requires 37 on the restored guest. A wider interval gives weaker evidence.
- **Isolate.** Application recovery requires a confirmed stop of the old VM. When a worker is dead, recovery requires a successful external fence. The only implemented infrastructure fencer is EC2. With no fencer the controller refuses dead-worker recovery.
- **Restore and verify.** The controller copies disks, prefers another healthy worker and probes the candidate directly through a guest tunnel. It then routes the port, verifies its target and checks the ingress endpoint. Cleanup follows promotion.
- **Resume.** A private journal records pending operations. A lost create response requires a unique matching candidate. A lost route response triggers a read of the current target. The journal lock protects one local state directory.

The [application recorder](bpf/flight-recorder/README.md) samples loopback UDP events into a 5,000-event ring. The default filter is Rust. The optional bpftime backend runs a fixed eBPF filter in userspace. Kernel tracing and OOM attribution remain future work.

## Verify application state

For an application that exposes `{"revision":37}` at `GET /state`, set `ha.state_key=revision` on a fresh protected workload. Use a top-level unsigned 64-bit integer that never decreases during normal operation. The controller reads it over the guest tunnel. A decrease triggers source isolation and recovery from the last good checkpoint, even if the old process later exceeds the previous value. The replacement must fall within the checkpoint's bounds. A missing or invalid field blocks validation. Disk-only recovery is disabled. The demo's `ha.counter=true` selects `counter`. Choose one label. A single field cannot establish database consistency.

## AWS test results

The live lab used one control and ingress host, two EC2 workers and a shared S3 pool. Clients used the same HTTP endpoint on port `30080` before and after recovery. The original report covers one or two runs per scenario.

| Scenario | Result | Observed on AWS |
| --- | --- | --- |
| Baseline | PASS | The counter matched acknowledged writes. Three healthy checkpoints had equal lower and upper bounds. |
| Controller restart | PASS | The new process retained the journal, saved checkpoints and workload ownership. |
| Application crash | PASS | After SIGABRT (6), a forensic point became ready. The replacement restored the counter and accepted another increment. |
| Application hang | PASS | After SIGSTOP, failed probes led to isolation and recovery with the expected counter. |
| Operator-initiated worker stop | PASS | The EC2 fencer stopped the source worker. The survivor restored the counter and took over the port. |
| Controlled rejoin | PASS | The returning worker became healthy. The stale guest was retired, cleanup finished and one writer remained. |
| Cross-worker placement | PASS | With faults on alternating workers, each crash or hang promoted a replacement on the other worker. |

The [AWS trial report](VALIDATION.md#aws-lab-results) documents the fault methods, counter readings and evidence limits. The worker stop used the controller's fence endpoint. Independent partition detection and recovery-time distributions remain untested. The [live benchmark guide](deploy/LIVE_TESTS.md) covers repeatable measurements, an external EC2 stop and redacted per-trial evidence.

## Limitations

Restoring a previous point can lose later acknowledged writes, repeat external effects and drop open connections. The counter check disables disk-only fallback for that workload. Local disk loss, control-host failure, multiple active controllers and application-level consistency are outside the demonstrated scope.

## Source guide

| Start here | Engineering question |
| --- | --- |
| [Engine](crates/aegis-core/src/engine.rs) and [journal](crates/aegis-core/src/journal.rs) | What can safely resume after interruption? |
| [Virtax adapter](crates/aegis-core/src/vx.rs) and [probes](crates/aegis-core/src/probe.rs) | Which machine actually received a request? |
| [Controller](crates/guardiand/src/main.rs) and [fencer](crates/aegis-core/src/fence.rs) | When is it safe to replace a writer? |
| [Catcher](crates/aegis-agent/src/catcher.rs), [worker trigger](crates/trigger/src/main.rs) and [counter](crates/demo-app/src/main.rs) | How does an incident reach the controller? |

[Engineering plan](PLAN.md) · [CI and packaging](.github/workflows/ci.yml) · [MIT license](LICENSE)
