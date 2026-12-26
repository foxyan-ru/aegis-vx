# Recovery decisions

## What the upstream interfaces provide

We reviewed Virtax at [defc4b8](https://github.com/boxd-sh/virtax/tree/defc4b89c7bf02fb8206424f1e828d8444fabe9f). Its [worker failure runbook](https://docs.virtax.dev/setup/worker-failure.md) describes machines remaining assigned to a failed worker. Its [traffic guide](https://docs.virtax.dev/build/switch-traffic.md) provides route changes. Aegis joins those primitives into a policy for a single workload. We found no equivalent turnkey policy in those guides. Check the installed release before assuming a feature gap.

## Why a durable state machine

[Temporal's workflow execution model](https://docs.temporal.io/workflow-execution) and [activity idempotency guidance](https://docs.temporal.io/activity-definition) motivate recording intent before a remote mutation and checking the outcome before trying again. The local journal stores a versioned snapshot and a bounded diagnostic trail. It has no Temporal server, distributed scheduling or deterministic history replay.

| Interruption | Restart behavior |
| --- | --- |
| Ready checkpoints exist | Load selection history before discovery can adopt another machine |
| Forensic capture failed or returned no ID before restart | Preserve the crash report privately, skip new captures and use normal isolation before restoring a healthy point |
| Captured forensic point is waiting | Retry the same ID within the original 60-second budget. On timeout retain the source and point, then isolate and restore. Worker death still requires fencing. |
| Application state falls below the saved floor | Persist isolation before another capture. A rebound on the original cannot displace the last good checkpoint. |
| Stop or fence interrupted | Check current observations and repeat isolation if still required |
| Copy reply lost | Find copies by operation label, validate ownership and recheck for delayed disks before another attempt |
| Create may have succeeded | Adopt one matching running machine. Multiple or mismatched results block recovery. With zero results, invalidate the previous boot disk before retrying. |
| Fenced worker returns with a retained writer | Confirm placement and stop the original. Keep its disks and forensic record. |
| Route reply lost | Read the target, skip a completed change and reject unrelated ownership |
| Public probe fails | Keep the candidate and retry verification |
| Retirement fails | Keep the old ID for cleanup on healthy ticks |

The journal uses a local file lock, private files, fsync and atomic rename on Linux. It assumes one controller and exclusive operational control of the workload. State corruption and configuration mismatch must be investigated. The state directory is sensitive and must be protected like cluster credentials.

## Retry safety

Virtax [allows repeated names](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/cli/src/words.rs#L9-L19). Each attempt uses a new operation label on copies and the replacement. The journal records the copy intent, then exact copied disk IDs before submitting the create. A failed copy is checked again before retry and during maintenance through three stable checkpoints. Reconcile the inventory manually if storage visibility lags beyond that window.

An empty machine listing alone is insufficient. The controller first removes the previous attempt's boot copy by ID. Virtax [refuses to remove an attached disk](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/cluster/src/apply.rs#L2532-L2554). If creation won the race, cleanup blocks and the next pass looks for the original candidate. If removal won, a late create cannot use the deleted boot disk. Only a successful removal or [Missing response](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/cli/src/failure.rs#L9-L19) completes that step. A legacy pending create without disk IDs requires manual review if no matching machine exists.

Three consecutive abandoned attempts exhaust the start budget across process restarts. Inspect storage, placement and operation labels before intervening. Infrastructure failures do not mark a healthy point corrupt. A rollback candidate outside the expected interval stays unrouted pending a valid state read.

## Journal upgrade

Back up a stopped controller's private state before deployment. Opening version 1 upgrades it atomically to version 2. The new version prevents an older controller from silently ignoring retention and state validation fields. In stable monitoring, the newest healthy checkpoint's upper bound initializes the application state floor. Older records cannot reconstruct points already pruned. Do not downgrade or replace the current journal with a stale backup.

The controller persists the crash report in the capture intent before calling Virtax. A rejected or interrupted capture leaves a private `incident-degraded-N.json`. HTTP 503 means evidence was unconfirmed. Crash handling wakes the control loop as soon as the handler releases the guard state lock. The demo launches its writer once and keeps the agent alive after the writer exits. A pending forensic point has a 60-second deadline from receipt of its ID, including downtime. This assumes a reliable controller clock. A lost reply may leave an untracked remote point. The operator must reconcile the inventory.

`retained_sources` maps protected originals to the unconfirmed forensic point ID, or null when unknown. These machines and their disks require manual inspection and retirement. The map is a record of retention decisions, not a live inventory. Never restart a retained writer. Keep the host isolated during rejoin. The stop check runs on a controller tick, so it cannot prevent execution before detection. Older v2 journals can reconstruct the last retained fence from `last_promotion`. Review any older retained entries manually. `last_promotion` links the source, selected checkpoint, destination and fencing outcome. Archive each trial before a later promotion overwrites it.

## Ideas from other platforms

- Fly.io's [Making Machines Move](https://fly.io/blog/machine-migrations/) describes migration as a state machine and discusses preserving network identity. Aegis preserves only the ingress endpoint. The guest address and existing connections can change. This is recovery from a previous point, with possible data loss.
- Fly.io's [Volume Expansion and Snapshot Restores](https://fly.io/blog/volumes-expand-restore/) motivates a separate restore drill. The manual counter test in [PLAN.md](PLAN.md#manual-restore-procedure) distinguishes resuming memory from a fresh boot using known writes.
- AWS's [SnapStart article](https://aws.amazon.com/blogs/compute/reducing-java-cold-starts-on-aws-lambda-functions-with-snapstart/) describes application hooks around restoration. A useful next check is whether the restored app can reconnect to a dependency before taking traffic. The demo implements a bounded application state check across capture and restore. Generic HTTP readiness alone only proves the handler answers.

## Operational boundaries

The [reported cluster trials](VALIDATION.md) cover a small number of recoveries. Independent worker-loss detection and isolated forensic replay still need validation. Hold fenced workers offline through retirement. A stale host can resume work after a manual restart. There is no transaction spanning EC2, Virtax and local storage. Partial disk copies, an interrupted capture before its ID is recorded and externally changed routes can require operator intervention. An unknown start result deliberately blocks blind recreation. A successful HTTP status cannot establish application consistency. Disk fallback loses RAM. The controller does not implement general purpose migration or multi-writer coordination.
