# What has been tested

## Automated evidence

[CI run 51942163408](https://github.com/foxyan-ru/aegis-vx/actions/runs/51942163408) on the test fork completed the workspace and package jobs for [fea2e3c](https://github.com/rainman456/aegis-vx/commit/fea2e3c768b2e299b122904a9dfe47bde0023b54). This is a historical baseline. Check the exact checkout SHA and job results when evaluating later changes.

| Check | What ran | Boundary |
| --- | --- | --- |
| [Recorder](tests/recorder.py) | Counter, guest agent, UDP sampling and crash opt-in check | Loopback. The package uses the Rust policy. A separate CI step tests the bpftime build. |
| [Controller restart](tests/restart.py) | Two real controller processes, one journal, a simulated lost route reply and route verification | The fixture supplies machine, disk and counter responses. |
| [Engine tests](crates/aegis-core/src/engine.rs) | Fake cluster, direct probe decisions, failed fencing, source stop barrier, lost create and route replies | These cases do not measure provider behavior or recovery speed. |
| [Release workflow](.github/workflows/ci.yml) | Linux binaries, two OCI images, version smoke checks and checksums | Packaging does not establish which binaries ran in a live trial. |

## Known failure under simulation

When forensic capture failed, the controller returned HTTP 503 before recording an incident. In a fault-injection variant of the restart fixture, a guest was modeled as coming back healthy with a zero counter. Three subsequent captures with zero bounds displaced the previous checkpoint at 37. This exposes a retention risk in the current engine. Pause automated fault trials until the controller protects the last known-good point through a failed capture and restart.

## AWS lab results

The [original trial record](https://github.com/rainman456/aegis-vx/blob/fea2e3c768b2e299b122904a9dfe47bde0023b54/README.md#L27-L51) reports seven passing scenarios on Virtax 0.1.21. The [AWS configuration](deploy/AWS.md) places control and ingress on one EC2 instance and the workload on one of two workers with a shared S3 pool. The client read `/state` through `http://<ctl>:30080`. The [results table](README.md#aws-test-results) summarizes one or two operator-run trials per scenario. The historical commit identifies the report. The exact deployed binary hashes and raw traces are unavailable here.

### Crash recovery at 42

| Stage | Recorded observation |
| --- | --- |
| Source | `mch_5da6…` on `worker-1` hosted the counter. |
| Fault | `POST /simulate-crash` called [Rust `abort()`](crates/demo-app/src/main.rs). The recorded signal was SIGABRT (6). |
| Evidence | Forensic point `pnt_6024…` reached ready. The restore audit recorded `min=42` and `max=42` for the healthy checkpoint. |
| Promotion | The controller logged `promotion verified` for `mch_179e…` on `worker-0`. The restored counter read 42. |
| Client check | The next increment on the original public port returned 43. |

The forensic point preserves crash evidence. The controller restores service from a healthy checkpoint. A ready forensic point alone cannot establish whether a debugger can read a core or produce a backtrace.

A **separate recorded crash trial** on 26 December 2026 showed signal 6, four increment events, a route matching the replacement in the journal, bounds of `[45,45]` and a restored counter of 45. The video awaits publication. The recording does not establish which checkpoint supplied those bounds.

### Other observations

- **Baseline and restart.** The counter matched acknowledged writes and three healthy points had equal bounds. After `systemctl restart aegis-guardian` the PID changed while the journal, checkpoints and ownership persisted.
- **Hang and placement.** The operator sent SIGSTOP to the demo application process. The controller isolated the unresponsive guest before restoring the counter. Across the alternating crash and hang trials the destination changed workers and no acknowledged write loss was observed.
- **Worker stop.** The operator requested `POST /fence/{worker}`. The [EC2 adapter](crates/aegis-core/src/fence.rs) called `StopInstances` and checked for `stopped`. The controller reported `DeadWorker`, recorded a fenced worker and promoted on the survivor with the expected counter. This exercised an operator-initiated stop. Detection of an unannounced outage or network partition remains open.
- **Rejoin.** The operator started the stopped instance in the EC2 console. The worker returned to `alive`, the stale machine was retired and the cleanup queue emptied. The operator observed one writer after rejoin.

The report contains no counts of uncertain in-flight requests or ten-trial timing distributions. The observed counter values cannot guarantee zero data loss or uninterrupted service. The [simulated capture failure](#known-failure-under-simulation) still blocks automated fault trials.

## Regression coverage

IDs refer to [the regression matrix](PLAN.md#4-recovery-regression-matrix). The [probe tests](crates/aegis-core/src/probe.rs) use a stub tunnel and loopback HTTP. The [engine tests](crates/aegis-core/src/engine.rs) use a fake cluster. These results describe software behavior in the fixtures.

| ID | Coverage | Evidence and remaining work |
| --- | --- | --- |
| P0-1 | Tested | Direct readiness rejects a 503 from the candidate while ingress returns 200. The inverse case also passes. |
| P0-2 | Partial | A delayed worker death with an unconfirmed stop blocks replacement until fencing succeeds. Exercise worker death while the forensic point is still pending. |
| P0-3 | Tested | The reopened controller recovers from the newest of three eligible checkpoints before a fourth capture. |
| P0-4 | Open | Separate tests cover immediate capture rejection and retrying the same pending point after restart. Durable retention after a failed capture remains unresolved. |
| P1-1 | Partial | Route and lost-create replies have tests. Fail individual disk copies, waits and creates, then reconcile ownership. |
| P1-2 | Partial | The engine checks three healthy ticks and a second internal failover. Exercise a second real webhook and a repeated live crash. |
| P1-3 | Partial | Initial discovery checks count, placement and route. Test stale labels, forensic copies and multiple workloads. |
| P1-4 | Partial | The adapter limits each CLI command to 90 seconds. Test hung processes and ambiguous external completion. |

Before further automated fault injection, close the P0 cases. Keep the lab isolated and compare the actual route, direct guest state, eligible point, source isolation and outstanding cleanup independently.

## Evidence to publish next

For each trial record the tested commit and image digests, host topology, source and destination aliases, fault mechanism, point age, confirmed writes, uncertain requests, first restored value and outstanding cleanup. Record the time to the first of three consecutive valid ingress responses and the actual sampling interval. Include failures in the denominator. Keep raw snapshots, incident files and credentials private.

The ten-trial series, live bpftime selection, guest kernel tracing, OOM attribution, partial-copy cleanup, repeated incidents and isolated forensic replay remain open. SIGKILL does not generate a core dump.
