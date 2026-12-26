# Live recovery evidence

Use a disposable two-worker [Virtax lab](VIRTAX.md) with the [AWS setup](AWS.md) for the EC2 scenario. The observer only reads the counter and local journal. The operator initiates each fault separately. Run one trial at a time. Each promotion can stop a machine and delete disks.

## Before the first fault

1. Record the tested Git SHA, successful CI run, binary checksums, guest and trigger image digests, Virtax version, detector timeout, checkpoint interval, instance types and client location. Match the deployed files against the artifacts. Get the observer and trigger scripts from that same checkout.
2. Confirm the [regressions](../VALIDATION.md#regression-coverage) pass for this SHA. Rehearse the [manual cross-worker restore](../PLAN.md#manual-restore-procedure) before handing the disposable counter to the controller. Check available storage and the recovery worker's capacity.
3. Before upgrading, stop the single controller in a stable maintenance window and back up its private state directory. The new controller upgrades journal v1 to v2 when opened. An old binary rejects v2. Never roll an old snapshot back over changed cluster ownership. Keep the original directory and one writer.
4. Use one managed guest with `ha.counter=true` and `ha.keep=3`. Keep the app reachable only by the controller and authorized test client. Verify both worker mappings and the rejoin procedure before any EC2 trial. Keep the optional operator fence endpoint disabled. Automatic EC2 fencing still needs the scoped role.
5. Use a private directory outside the checkout on the control host. In a shell at the repository root, set `STATE` to the controller's absolute `state.json` path, `APP_URL` to its reachable ingress origin, `REVISION` to the full deployed Git SHA and `EVIDENCE` to a new private directory. Use Python 3.10+ and the same operator context as the cluster. Do not copy tokens into evidence files.

## One trial

Run read-only inventory checks before and after each trial. Keep the output private.

```sh
umask 077
: "${STATE:?}" "${APP_URL:?}" "${REVISION:?}" "${EVIDENCE:?}"
export APP_URL
vx node list --json
vx machine list --json
vx port list --json
vx point list --json
vx disk list --json
curl -fsS --max-time 2 "$APP_URL/state"
```

Confirm exactly one active managed writer, one controller, known placement and a matching port target. Check `phase` is `Monitor`, `incident` is null and `cleanup` is empty. Reconcile any retained sources or orphan disks before proceeding. Stop for missing evidence, unclear ownership or unrelated workloads.

Advance the disposable counter to a nonzero value with one sequential writer. Pause writes, wait for three healthy ready points with equal bounds matching that value and keep writes paused until verification finishes. Record the last acknowledgement. For each trial choose a unique positive number and one scenario. Start the observer in terminal A.

```sh
scenario=crash
trial=1
python3 chaos/benchmark.py observe --state "$STATE" --revision "$REVISION" \
  --scenario "$scenario" --trial "$trial" --seconds 600 \
  --output "$EVIDENCE/$scenario-$trial.jsonl"
```

Wait for the ready prompt. Prepare the applicable action below in terminal B or the EC2 console. Press Enter in A immediately before the operator performs that single action. Keep the same ingress URL for all samples.

| Scenario | Operator action | Independent checks |
| --- | --- | --- |
| `crash` | On the isolated opt-in demo, run `APP_URL="$APP_URL" bash chaos/trigger_app_crash.sh`. | Confirm SIGABRT (6), report, forensic status, isolation, selected healthy point and replacement. A disconnected client alone proves nothing. |
| `hang` | Set `MACHINE` to the verified current demo ID. Run `MACHINE="$MACHINE" bash chaos/trigger_hang.sh`. | Confirm the child is stopped, probe failures accumulate and the source stops before creation. |
| `console-stop` | In the EC2 console the operator stops only the current source worker, without notifying Aegis. Leave the control host and survivor running. | No `/fence` request. Confirm the worker becomes dead, EC2 reports stopped and the controller confirms fencing before replacement. Compare timestamps with the EC2 event and controller log. |

The console drill demonstrates an externally initiated outage from the controller's perspective. A graceful EC2 stop cannot establish network partition safety or sudden power-loss behavior. If Aegis responds as a hang or never fences, record the observed outcome. Do not relabel the trial or force a successful result with another fault.

## Decide the outcome

The collector requires an observed failed read, a matching `last_promotion` on another worker, an exact checkpoint interval, a memory restore, the expected signal and three consecutive correct reads **after** observing the promotion. For worker loss it also checks the fenced worker. A wrong value, timeout, missing outage or mismatched promotion exits nonzero. Preserve the file even on failure.

Independently compare the source, selected point, disk copy, new machine, direct guest value, unchanged port ID, route target and public state. Check that the original cannot write. Save the controller's `restore state audit` and `promotion verified` lines. Verify the next single acknowledged increment. If evidence is missing, flag the trial for review even when the observer exits zero.

Check retirement and rejoin separately from availability. A retained source or nonempty cleanup queue needs investigation. Keep the old worker isolated until the stale guest cannot resume writes. Follow the [controlled rejoin procedure](AWS.md#6-rejoin-and-cleanup) under operator supervision. Stop the series on any safety violation. Resume only after ownership, inventory, evidence and three fresh points are reconciled.

## Timing and publication

Start with one supervised trial per scenario. Target at least ten attempts per scenario on a single revision and setup. Use separate evidence directories for different setups. Record blocked trials in the ledger. Never discard a failed or interrupted run. Summarize every started trial in that directory.

```sh
python3 chaos/benchmark.py summary "$EVIDENCE"/*.jsonl
```

The clock starts at the manual marker. Report **marker to verified recovery** in milliseconds. It includes operator delay, detection, provider latency, sampling and journal observation. The endpoint is the completion of the first of the three correct reads. Samples include monotonic request start and end offsets, with a 250 ms sleep between attempts and a one-second HTTP socket timeout. Report actual sample gaps. Measure fault-to-response separately if a synchronized fault timestamp exists.

The summary groups by revision and scenario. It reports all attempts, observer recoveries, unsuccessful runs and success-only median, nearest-rank p95 and worst time. For ten successful samples p95 equals the maximum. Publish the sample count and all failures beside the timings. Report independent verification failures separately. Do not claim a latency guarantee.

For a separate continuous-write exercise use [the sequential writer](../chaos/write_counter.py) and a time-aligned external reader. Record acknowledgements and uncertain requests separately. The paused-counter observer cannot measure loss under load.

Keep raw controller logs, journal copies, cloud records, aliases and identifiers private. Publish reviewed sample JSONL, a per-trial outcome ledger, redacted log excerpts and a point-to-machine table keyed by trial. The observer hashes resource names into stable aliases. Review timestamps, counter values and aliases before release. Never publish credentials, addresses, core dumps, snapshots or full incident reports.
