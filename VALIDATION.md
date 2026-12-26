# What has been tested

## Automated evidence

[CI run 51942163408](https://github.com/foxyan-ru/aegis-vx/actions/runs/51942163408) on the test fork completed the workspace and package jobs for [fea2e3c](https://github.com/rainman456/aegis-vx/commit/fea2e3c768b2e299b122904a9dfe47bde0023b54). This is a historical baseline. Check the exact checkout SHA and job results when evaluating later changes.

| Check | What ran | Boundary |
| --- | --- | --- |
| [Recorder](tests/recorder.py) | Counter, guest agent, UDP sampling and crash opt-in check | Loopback. The package uses the Rust policy. A separate CI step tests the bpftime build. |
| [Controller restart](tests/restart.py) | Two real controller processes, one journal, a simulated lost route reply and route verification | The fixture supplies machine, disk and counter responses. |
| [Engine tests](crates/aegis-core/src/engine.rs) | Fake cluster, direct probe decisions, failed fencing, source stop barrier, lost create and route replies | These cases do not measure provider behavior or recovery speed. |
| [Release workflow](.github/workflows/ci.yml) | Linux binaries, two OCI images, version smoke checks and checksums | Packaging does not establish which binaries ran in a live trial. |

## Capture failure regression

Previously, a failed forensic capture returned HTTP 503 while the guard remained in Monitor. Three healthy-looking captures at zero could displace the checkpoint at 37.

The [process regression](tests/restart.py) runs the real controller with a simulated Virtax CLI. It rejects forensic capture, resets the source to zero, checks for HTTP 503 and the saved report, restarts the process and refuses three source stops. The only bounds remain `[37,37]`. Once isolation succeeds the controller restores from `pnt_1`, reconciles a lost route reply across another restart and keeps the old source out of automatic cleanup. The simulated guest supplies the restored value. This test exercises selection and ordering.

The [engine tests](crates/aegis-core/src/engine.rs) also cover interrupted capture, a pending point during worker death, periodic capture failure followed by state regression and v1 journal upgrade. The rebound test blocks the source stop, restarts the controller and advances the original from 0 to 42. The replacement still uses the point at 37. The [entrypoint test](tests/entrypoint.py) checks that the agent stays up while the simulated app launches just once. The process test accepts a crash with a 120-second capture interval and requires recovery to start inside its 20-second observation window. Live confirmation on the new revision remains pending.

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

The report contains no counts of uncertain in-flight requests or ten-trial timing distributions. The observed counter values cannot guarantee zero data loss or uninterrupted service. These historical runs predate the [retention fix](#capture-failure-regression).

## Regression coverage

IDs refer to [the regression matrix](PLAN.md#4-recovery-regression-matrix). The [probe tests](crates/aegis-core/src/probe.rs) use a stub tunnel and loopback HTTP. The [engine tests](crates/aegis-core/src/engine.rs) use a fake cluster. These results describe software behavior in the fixtures.

| ID | Coverage | Evidence and remaining work |
| --- | --- | --- |
| P0-1 | Tested | Direct readiness rejects a 503 from the candidate while ingress returns 200. The inverse case also passes. |
| P0-2 | Tested | Delayed death and death during pending evidence both require isolation. Contradictory reachability blocks promotion. |
| P0-3 | Tested | The reopened controller recovers from the newest of three eligible checkpoints before a fourth capture. |
| P0-4 | Tested | Capture failure preserves the report and eligible point across restart. A known pending point is retried by ID up to a persisted deadline. A returning retained writer is stopped without deleting disks. Unconfirmed evidence keeps the original machine out of cleanup. |
| P1-1 | Partial | The simulator covers a delayed orphan copy, rejected create, delayed visibility after a lost create reply, retry exhaustion and a lost route reply. Multi-disk and live provider failure trials remain open. |
| P1-2 | Partial | The engine checks three healthy ticks and a second internal failover. Exercise a second real webhook and a repeated live crash. |
| P1-3 | Partial | Initial discovery checks count, placement and route. Test stale labels, forensic copies and multiple workloads. |
| P1-4 | Partial | The adapter limits each CLI command to 90 seconds. Test hung processes and ambiguous external completion. |

Run the P0 suite against the exact deployment revision before [supervised live trials](deploy/LIVE_TESTS.md). Keep the lab isolated and compare the actual route, direct guest state, eligible point, source isolation and outstanding cleanup independently.

## Evidence to publish next

For each trial record the tested commit and image digests, host topology, source and destination aliases, fault mechanism, point age, confirmed writes, uncertain requests, first restored value and outstanding cleanup. Record the time to the first of three consecutive valid ingress responses and the actual sampling interval. Include failures in the denominator. Keep raw snapshots, incident files and credentials private.

The ten-trial series, live bpftime selection, guest kernel tracing, OOM attribution, partial-copy cleanup, repeated incidents and isolated forensic replay remain open. SIGKILL does not generate a core dump.
