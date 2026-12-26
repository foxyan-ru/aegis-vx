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

## Reported field observations

The owner reported one or two trials per scenario on a two-worker Virtax 0.1.21 cluster. These observations have no public raw trace attached. The recorded crash video has not been published. Keep measurements from different trials separate.

| Observation | Evidence limit |
| --- | --- |
| Controller restarted with the same journal and retained ownership | Recovery from three saved points before a new capture is a separate regression. |
| Demo abort and suspended process recovered across workers on the same port | `POST /simulate-crash` calls `abort()`, giving SIGABRT (6). The hang drill sends SIGSTOP to the demo child. |
| One reported restore had equal bounds of 42 and a subsequent increment of 43 | This checks a particular counter value. No continuous-write loss distribution or in-flight request accounting was supplied. |
| A forensic point became ready after an abort | Isolated copy, readable core, debugger backtrace and end-to-end event attribution are unverified. |
| Operator requested `/fence/{worker}`, stopping a worker through the EC2 adapter. Recovery and controlled rejoin were reported. | Independent failure detection, a live partition and repeated rejoin safety remain open. |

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
