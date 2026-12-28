# Aegis-VX engineering plan

## 1. Objective

Recover one stateful HTTP counter on a second Virtax worker using a ready point from the first. Keep the public endpoint stable and measure exactly which writes survive. Separately, test whether an isolated copy of a crash point yields a readable core.

See [validation status](VALIDATION.md) for completed trials and open questions. This document describes the target behavior and acceptance criteria. Start with [the local lab](deploy/LAB.md).

## 2. Scope and limits

Use two dedicated x86-64 workers, one control and ingress host, one shared pool, one protected workload and one ingress port. The same subnet keeps this a single-zone worker recovery experiment. Control-host, ingress, regional and storage outages are outside the availability claim.

A point captures machine state at an instant. Two successful probes establish observed application health, without proving database consistency. Writes after capture can disappear, external effects can repeat, connections drop and a restored guest can change address. A cold boot is a separate degraded outcome.

## 3. Architecture and implementation status

```text
client ──► Virtax ingress ──► active guest ──► in-memory counter
                                 │
                             crash catcher
                                 │
                                 ▼
                      worker trigger ──► WhoIs on worker socket
                                 │
                                 ▼
                          guardiand on ctl ──► optional worker fencer
                                 │
                                 ▼
                             vx / Virtax ──► workers sharing storage
```

The [README](README.md) describes the current binaries and smoke tests. These gates are acceptance criteria. See [DESIGN.md](DESIGN.md) for the implemented subset and remaining failure windows. Keep Rust, the existing Cluster abstraction and the CLI adapter. Record real CLI JSON fixtures from the pinned release, with private values removed. Compare them with the adapter tests before changing transports.

## 4. Recovery regression matrix

These cases describe the required tests. The [evidence table](VALIDATION.md) tracks current coverage.

| ID | Invariant | Acceptance test |
| --- | --- | --- |
| P0-1 | Probe the intended candidate | Healthy candidate and failed ingress pass direct readiness. Broken candidate and healthy ingress fail it. |
| P0-2 | No replacement before isolation | Delay worker death beyond three failed probes. Fail the source stop, transition the worker to dead and require successful fencing before create. |
| P0-3 | Restart preserves eligibility | Save three healthy points, reopen the journal and recover from the newest before another capture. |
| P0-4 | Preserve crash evidence | Fail capture and readiness independently. Assert no early acknowledgement, durable evidence or explicit degraded state, and no premature cleanup across restart. |
| P1-1 | Resource ownership | Fail each copy, create and route separately, including ambiguous replies. Reconcile copied disks and preserve healthy points. |
| P1-2 | One incident lifecycle | Accept a crash, capture three healthy points and accept another webhook. Select the newest eligible point. |
| P1-3 | Discovery | Reject multiple active workloads. Exclude orphan candidates, retired machines and isolated forensic copies. |
| P1-4 | Bounded external calls | Stall capture, wait and create. Confirm deadlines, inspect real outcomes and prevent duplicate mutations. |

## 5. Test environments

- [Docker, native Linux or a VPS](deploy/LAB.md) for automated checks without infrastructure.
- [One KVM host](deploy/VIRTAX.md#one-host) for guest integration and same-host application recovery.
- [Two KVM workers](deploy/VIRTAX.md#two-workers) for genuine cross-worker restoration on shared storage.
- [AWS EC2 and S3](deploy/AWS.md) for the two-worker configuration used in the [reported AWS trials](VALIDATION.md#aws-lab-results), including the EC2 fence and controlled rejoin.

A dead-worker trial additionally requires an infrastructure fencer. The current controller only implements external fencing for EC2. On other providers keep both workers online and limit fault tests to application recovery after confirmed source stop.

## 6. Validation gates

Keep automatic management disabled and the lab free of unrelated workloads during manual validation. Record pass, fail or blocked with a timestamp, release and supporting log for each gate. Keep prior observations separate from a new run.

1. **Host readiness.** Boot a disposable VM on each worker independently. Verify guest networking, private health access, ingress and a ready point. Node membership alone is insufficient.
2. **Manual memory restore.** Use the procedure below before testing automation.
3. **Retirement.** Check how the pinned release handles a machine whose worker is stopped. Keep the old host isolated until stale execution is prevented. Verify controlled rejoin without a second writer or duplicate guard.
4. **Guest crash handling.** In a disposable guest, verify core-pipe settings, caller identity through the trigger and availability of matching debug symbols. Restore a forensic copy on an isolated network with access only to required identity services. Confirm a readable core and useful backtrace. Try an EFI guest if the OCI kernel lacks required features.
5. **Recorder feasibility.** Run the [bpftime application test](bpf/flight-recorder/README.md). For the separate kernel backend verify guest BTF, tracepoint names and minimal Aya program loading. Confirm a real event reaches an incident report before expanding coverage.
6. **Controller restart.** Restart after three ready healthy captures. Recover without taking another checkpoint. Repeat while a cutover is pending and verify one active machine.
7. **Automated recovery.** Require the P0 tests, then repeat the manual experiment with the controller responsible for selection, fencing and cutover. Archive timings and failures separately.

### Manual restore procedure

1. Run one unlabelled counter on worker-0 and record its machine ID, network, device names, public port ID and current route. Use a client outside the failed worker. Confirm a fresh counter is zero.
2. Increment to a known nonzero value such as 37. Pause writes, save the response and record capture time. Run `vx machine capture "$M" --json`, record the point ID as `P`, then run `vx point wait "$P"`. Inspect `vx point get "$P" --json` and retain the disk mapping.
3. Increment to 42 and pause again. For a first rehearsal, isolate the original VM and verify the copy path. Verify the old machine is stopped and cannot resume before starting the copy.
4. Set `DEST` to worker-1 for cross-worker recovery or worker-0 for a single-host rehearsal. Copy every point disk with `vx disk copy` and wait for each copy with `vx disk wait`. For the single boot-disk demo, use the command below with the copied disk ID, a unique name and the original network ID. Additional disks require corresponding block device mappings.

```bash
vx machine create "$COPY" --point "$P" --name "$NEW_NAME" \
  --on "$DEST" --net "eth0=$NET" --wait --json
```

5. Record the returned machine ID as `M2`. Use a verified machine-specific channel such as a supported Virtax guest tunnel. Confirm the selected placement, health and counter **37** before routing. Zero indicates a cold boot. A value of 42 suggests the wrong target or point.
6. Run `vx port route "$PORT_ID" --to "${M2}:eth0:8080"`. Read back the target. Verify 37 through the original endpoint and confirm the next increment returns 38. Save the timestamps and check for stale machines and orphan disks before cleanup.

## 7. Recovery design targets

### Checkpoint lifecycle

Serialize operations by stable workload ID. Probe the active machine directly, capture, wait for readiness, then probe it again. Persist ID, source generation, capture and readiness times, disk mapping and health evidence. Select only verified points captured before the first observed trouble. Protect in-use points from pruning. Retain three healthy points by default and manage forensic evidence separately.

### Recovery sequence

1. Record incident ID, original machine, placement, first failure time and route. Recheck worker state. A probe failure alone cannot distinguish a hang from a partition.
2. For a dead and unreachable worker, require a supported fencer and independent confirmation of isolation. For unknown or contradictory observations, hold promotion and alert. For an application failure on a live host, capture evidence first and verify the original can no longer write before starting the replacement.
3. Start from the newest eligible point on a confirmed healthy worker. Track all copied disks and candidate IDs. Retry direct readiness within a bounded startup window. Never use the original public route as proof of candidate readiness.
4. Move the single port, read back the target and check the public application. On ambiguous results inspect the real route before retry or deletion. Keep any machine still targeted by a route.
5. Commit ownership, queue old-resource cleanup and verify isolation after worker return. Clear the incident after three consecutive healthy checkpoints, including recoveries initiated by the webhook.

Journal each intended mutation and its observed outcome in a durable local store on ctl. On restart reconcile machines, points, routes and pending operations before discovery resumes. Apply deadlines to every subprocess. A timeout can leave an operation completed remotely. Distinguish infrastructure errors from corrupt points. Only retry older points when evidence implicates the restored state. Limit memory attempts to three per incident. Allow disk-only fallback only from validated disks with an explicit degraded outcome.

### Crash evidence and recorder

The demo entrypoint configures a Linux core pipe. On a core-producing SIGABRT or SIGSEGV, the catcher reports through the worker trigger. Resolve identity with WhoIs, persist the incident and wait for forensic readiness before acknowledging capture. Separate this acknowledgement from production replacement. If capture fails, record the failure and retain the original in isolation until the evidence policy permits cleanup.

Verify the trigger receives its worker socket, private controller URL and shared token. Its current config reader does not supply the URL and token from JSON. Align nested request deadlines and exercise lost acknowledgements. Restored copies must stay outside production discovery and have no production side effects.

Extend the application recorder with kernel events only after verifying guest support. Add OOM victim reporting separately because SIGKILL does not produce a core. Track dropped events, bound report size and retain actual events with the incident. Restrict access to cores and snapshots, which may contain secrets. Define an expiry date for each test run.

## 8. Implementation order

1. Verify the P0 suite on the deployment SHA and collect [live recovery evidence](deploy/LIVE_TESTS.md).
2. Track partial disk copies, bound retries and test lost acknowledgements independently of ordinary command failures.
3. Exercise two successive webhook incidents and test discovery with multiple or stale candidates.
4. Repeat manual restore on a documented non-cloud setup. Verify incident contents and isolated crash replay before expanding recorder scope.

## 9. Measurement and evidence

Run a continuous external writer that records timestamped successful increments and a separate reader sampling state. The [polling script](chaos/poll_state.sh) only reads. For hang tests, identify and verify the suspended demo process. The hang script checks the recorded child PID, executable and stopped state. Separate operator fencing from independent failure detection.

The 28 December 2026 campaign ran on release 0.1.2 (`8a78cbe5101ecc5b4bb375042001048aae1a2211`) and completed the series below. Use [the observer](chaos/benchmark.py) for paused-counter trials and label its manual marker separately from actual fault timestamps. Keep controller restart checks separate from cross-worker timing runs. Include unsuccessful and blocked runs. Use one external clock for fault injection and public recovery. Record first failed request, detection, fence confirmation, point selection, copy, boot, direct readiness, route change and three consecutive successful public checks. Report elapsed time from fault to the first of those three successes and the sampling interval.

| Scenario | Successful / attempted | Median / p95 / worst recovery | Lost acknowledged writes | Orphans |
| --- | --- | --- | --- | --- |
| Worker loss (EC2 console stop) | 2/3 attempted (trial 1 invalid; trial 4 declined) | 44,617 / — / 55,078 ms (n=2 valid; descriptive only) | Not measured | — |
| Application abort (Crash) | 10/10 | Not measured in this campaign | Median 84.5; worst 106; total 727 (10/10) | — |
| Confirmed hang | 10/10 valid promotions; 9/10 observer-completed | 40,500.5 / 47,422 / 47,422 ms (n=9) | Not measured | — |
| Controller restart | Not rerun | — | — | — |

Hang trial 10's observer timed out after a local SSH tunnel failed; its controller promotion was valid at 49,157 ms and a post-trial check returned 2,224, but it is excluded from timing statistics. Crash restoration rolls back to a checkpoint and lost acknowledged writes made after the restored checkpoint in all ten trials; [BENCHMARK_RESULTS.md](BENCHMARK_RESULTS.md) and [TEST_REPORT.md](TEST_REPORT.md) report the measured ranges and exclusions.

Compute checkpoint age from capture time to fault time. For the single sequential writer, compare the last acknowledged value before failure with the first restored value before new writes. Record uncertain in-flight requests separately. Report capture pause and readiness latency independently. A 10-second sleep between iterations does not guarantee a 10-second recovery point.

## 10. References

- [Virtax worker prerequisites](https://docs.virtax.dev/setup/install/servers.md)

- [Bucket pool credentials](https://docs.virtax.dev/setup/bucket-pool.md) and [worker failure](https://docs.virtax.dev/setup/worker-failure.md)
- [Host services](https://docs.virtax.dev/setup/services.md) and [vx reference](https://docs.virtax.dev/reference/vx)
