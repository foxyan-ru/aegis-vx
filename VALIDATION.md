# What has been tested

## Automated evidence

[Release 0.1.2](https://github.com/rainman456/aegis-vx/commit/8a78cbe5101ecc5b4bb375042001048aae1a2211) passed [CI run 52012825626](https://github.com/foxyan-ru/aegis-vx/actions/runs/52012825626): workspace format, clippy, release build and tests, the isolated Docker lab, Linux release packaging and packaged smoke checks. The live campaign below used this release. The [earlier CI run 51942163408](https://github.com/foxyan-ru/aegis-vx/actions/runs/51942163408) for [fea2e3c](https://github.com/rainman456/aegis-vx/commit/fea2e3c768b2e299b122904a9dfe47bde0023b54) is a historical baseline; check the exact checkout SHA and job results when evaluating later changes.

| Check | What ran | Boundary |
| --- | --- | --- |
| [Recorder](tests/recorder.py) | Counter, guest agent, UDP sampling and crash opt-in check | Loopback. The package uses the Rust policy. A separate CI step tests the bpftime build. |
| [Controller restart](tests/restart.py) | Two real controller processes, one journal, a simulated lost route reply and route verification | The fixture supplies machine, disk and counter responses. |
| [Engine tests](crates/aegis-core/src/engine.rs) | Fake cluster, direct probe decisions, failed fencing, source stop barrier, lost create and route replies | These cases do not measure provider behavior or recovery speed. |
| [Release workflow](.github/workflows/ci.yml) | Linux binaries, two OCI images, version smoke checks and checksums | Packaging does not establish which binaries ran in a live trial. |

## Capture failure regression

Previously, a failed forensic capture returned HTTP 503 while the guard remained in Monitor. Three healthy-looking captures at zero could displace the checkpoint at 37.

The [process regression](tests/restart.py) runs the real controller with a simulated Virtax CLI. It rejects forensic capture, resets the source to zero, checks for HTTP 503 and the saved report, restarts the process and refuses three source stops. The only bounds remain `[37,37]`. Once isolation succeeds the controller restores from `pnt_1`, reconciles a lost route reply across another restart and keeps the old source out of automatic cleanup. The simulated guest supplies the restored value. This test exercises selection and ordering.

The [engine tests](crates/aegis-core/src/engine.rs) also cover interrupted capture, a pending point during worker death, periodic capture failure followed by state regression and v1 journal upgrade. The rebound test blocks the source stop, restarts the controller and advances the original from 0 to 42. The replacement still uses the point at 37. The [entrypoint test](tests/entrypoint.py) checks that the agent stays up while the simulated app launches just once. The process test accepts a crash with a 120-second capture interval and requires recovery to start inside its 20-second observation window. The 28 December live campaign below ran against release 0.1.2.

## AWS lab results

### 28 December 2026 campaign

The fresh campaign ran on release 0.1.2 (`8a78cbe5101ecc5b4bb375042001048aae1a2211`), Virtax 0.1.21. The [AWS configuration](deploy/AWS.md) placed control and ingress on one EC2 instance and the workload on one of two workers with a shared S3 pool. A single protected counter workload was exercised through the same public ingress URL before and after each fault. Sanitized per-trial evidence is in `evidence/`; [RECOVERY_EVIDENCE.md](RECOVERY_EVIDENCE.md) is the index and [BENCHMARK_RESULTS.md](BENCHMARK_RESULTS.md) gives aggregates.

| Series | Attempts | Result |
| --- | --- | --- |
| Crash data-loss | 10 | 10/10 recovered with valid `Crash` promotions on the other worker. |
| Hang | 10 | 10/10 valid cross-worker promotions; 9/10 observer runs completed; trial 10's observer timed out after a local SSH tunnel failed. |
| EC2 console worker stop | 3 attempted (trial 4 declined) | 2/3 valid cross-worker recoveries with the source worker fenced; trial 1 ended in observer timeout with no promotion. |

#### Crash and acknowledged-write loss

The fresh baseline was 2,224 with three healthy points at `[2224,2224]`. One sequential writer issued 10,750 acknowledged requests across ten outage clusters and 52 uncertain requests. Rollback to the pre-fault checkpoint lost acknowledged writes in every trial: median **84.5**, worst **106**, total **727**. The restored values in trial order were 2466, 2967, 3467, 3967, 4571, 5074, 10585, 10987, 11387 and 11787. The cross-check `2224 + 10750 - 727 = 12247` matched the final writer acknowledgement and controller final state. All ten guardian restore audits matched the reconstructed restored count and the plan target/candidate point and machine.

Trial 6 was reconstructed after the phase-1 runner failed before appending its trial record. Its inputs were the phase-1 runner output, `guardian.log`, `writer.jsonl` and the trial-7 continuation; `trigger_start_ns` is `null`. The separate reader stopped while the writer was still active, so the final controller state floor is authoritative.

#### Hang

Nine observer runs completed with per-trial marker-to-recovery times 46906, 42937, 41094, 38703, 47172, 47422, 38468, 39907 and 39265 ms: median **40,500.5 ms**, nearest-rank p95 **47,422 ms**, worst **47,422 ms**. Trial 10's observer timed out after its local SSH tunnel stopped listening, but the controller promotion was valid at 49,157 ms and the post-trial check returned counter 2224 with three healthy points; trial 10 is excluded from the timing statistics. The single aborted setup attempt before trial 1 exited with `rc=2` before fault injection.

#### EC2 console worker stop

The operator stopped the source worker in the EC2 console without notifying Aegis. Trial 1 (`worker-0` source) reached observer timeout with no recorded promotion and is excluded from recovery counts. Trial 2 (`worker-1` -> `worker-0`) and trial 3 (`worker-0` -> `worker-1`) produced valid promotions at **55,078 ms** and **34,156 ms**, with expected bounds `[2213,2213]`, `fenced=true` and one cleanup entry at promotion. Trial 4 was declined. Two valid samples do not support a robust latency distribution. A graceful console stop does not establish network-partition or sudden power-loss safety.

#### Not rerun

Controller restart, controlled rejoin, dedicated forensic replay and the earlier Matrix C/D/E suites were not rerun in this campaign and are not claimed from it. Observer timings start at the manual marker, not at a synchronized fault timestamp.

## Regression coverage

IDs refer to [the regression matrix](PLAN.md#4-recovery-regression-matrix). The [probe tests](crates/aegis-core/src/probe.rs) use a stub tunnel and loopback HTTP. The [engine tests](crates/aegis-core/src/engine.rs) use a fake cluster. These results describe software behavior in the fixtures.

| ID | Coverage | Evidence and remaining work |
| --- | --- | --- |
| P0-1 | Tested | Direct readiness rejects a 503 from the candidate while ingress returns 200. The inverse case also passes. |
| P0-2 | Tested | Delayed death and death during pending evidence both require isolation. Contradictory reachability blocks promotion. |
| P0-3 | Tested | The reopened controller recovers from the newest of three eligible checkpoints before a fourth capture. |
| P0-4 | Tested | Capture failure preserves the report and eligible point across restart. A known pending point is retried by ID up to a persisted deadline. A returning retained writer is stopped without deleting disks. Unconfirmed evidence keeps the original machine out of cleanup. |
| P1-1 | Partial | The simulator covers a delayed orphan copy, rejected create, delayed visibility after a lost create reply, retry exhaustion and a lost route reply. Multi-disk and live provider failure trials remain open. |
| P1-2 | Partial | The fresh campaign exercised ten sequential live Crash recoveries with three healthy points before each trial. Targeted checks for a second webhook within one unresolved incident and newest-point selection remain. |
| P1-3 | Partial | Initial discovery checks count, placement and route. Test stale labels, forensic copies and multiple workloads. |
| P1-4 | Partial | The adapter limits each CLI command to 90 seconds. Test hung processes and ambiguous external completion. |

Run the P0 suite against the exact deployment revision before [supervised live trials](deploy/LIVE_TESTS.md). Keep the lab isolated and compare the actual route, direct guest state, eligible point, source isolation and outstanding cleanup independently.

## Published evidence and remaining gaps

The 28 December 2026 evidence set in `evidence/` records the tested release, host topology, per-trial aliases, fault mechanism, counter observations, uncertain requests, restored values, recovery timing where measured and exclusions. Raw snapshots, incident files, controller logs, cores and credentials remain private. See [evidence/README.md](evidence/README.md) and [RECOVERY_EVIDENCE.md](RECOVERY_EVIDENCE.md).

Live bpftime selection, guest kernel tracing, OOM attribution, partial-copy cleanup, isolated forensic replay, and controlled controller restart and rejoin on this revision remain open. SIGKILL does not generate a core dump.
