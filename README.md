# Aegis-VX

A Rust controller for self-healing checkpoint failover and an eBPF flight recorder for [Virtax](https://virtax.dev) microVMs. It recovers a stateful HTTP counter on a second worker from a ready Virtax point and keeps the same public port serving after the original worker fails.

**Hackathon entry.** Built for the Virtax Holiday Hackathon (21 Dec 2026 – 2 Jan 2027). Cross-worker crash, hang, worker-loss and rejoin were validated on a live two-worker AWS lab; see [Built during the hackathon](#built-during-the-hackathon) below.

**Experimental.** Use a disposable workload on dedicated test workers. The controller can stop an entire EC2 worker and remove machines and disks.

## Built during the hackathon

All code, tests, lab work and the demo video were produced between 21 Dec 2026 and 2 Jan 2027. Everything is Rust (no Go); eBPF is Rust via `aya`.

### What was built

| Piece | Purpose |
| --- | --- |
| `aegis-core` recovery engine | Evidence → Isolate → Restore → Starting → Check → Route → Verify phases, durable phase journal, incident tracking, counter restore audit, point retention (`MAX_POINT_ATTEMPTS=3`) |
| EC2 fencing (`Ec2Fencer`) | SigV4/IMDSv2 worker stop on dead-worker detection; operator fence endpoint for controlled tests; fail-closed `LoggingFencer` when unconfigured |
| Crash catcher + trigger | `core_pattern` pipe in the demo guest, worker-side `WhoIs` identity over gRPC, crash report forwarding to `guardiand` with a shared secret |
| `guardiand` HTTP API | Health, crash webhook, operator `/fence`, journal-backed state, env-guarded admin token |
| Flight recorder (`aegis-agent`) | 5,000-event ring, default Rust policy (`seq % 16 == 0 \|\| wait >= 1000us`), optional bpftime eBPF filter, forensic signal/increment capture |
| `demo-app` | In-memory HTTP counter with `/health`, `/state`, `/increment`, `/simulate-crash` |
| CI + release pipeline | GitHub Actions: fmt, clippy `-D warnings`, release build, workspace tests, integration tests; release package with SHA256SUMS and manifest |
| Chaos + observation scripts | Crash/hang/worker-loss triggers, state poller, continuous counter writer, read-only `observe.py` for asciicast capture |
| Demo video | Terminal Studio rendering of a real crash-recovery trial (1600×900, silent, ≤3 min) |

### Live lab results (two-worker AWS cluster, Virtax 0.1.21)

All faults were injected through the **public** URL `http://<ctl>:30080` after the security group was opened. Counter values are guest `/state` reads after recovery.

| Trial | Fault | Result | Evidence |
| --- | --- | --- | --- |
| Baseline | — | PASS | Ack writes match counter; 3 healthy points with equal bounds |
| Control restart | `systemctl restart aegis-guardian` | PASS | New PID; journal, points and ownership retained |
| Crash | `POST /simulate-crash` (SIGSEGV → core pipe) | PASS | `promotion verified`; forensic point ready (`signal=6`); counter restored exactly; next increment succeeds |
| Hang | `kill -STOP` on demo-app | PASS | Probe failures → isolate → restore; counter restored exactly |
| Worker loss | Operator fence → EC2 stop of source worker | PASS | DeadWorker detected; promote on surviving worker; `fenced_worker: Some(...)`; counter restored exactly |
| Controlled rejoin | Start stopped worker in EC2 Console | PASS | Worker rejoins `alive`; stale machine retired; cleanup empties; no double-writer |
| Cross-worker crash/hang | Faults alternating workers | PASS | Each promotion landed on the *other* worker; counter never lost an acknowledged write |

Representative crash promotion: `mch_5da6…(worker-1) → mch_179e…(worker-0)`, restore audit `min=max=42`, forensic `pnt_6024…` ready, public increment → 43.

### What this proves and what it does not

**Proven on the live lab:** same public port survives crash, hang and worker loss; acknowledged in-memory counter restores exactly; one active machine after each cutover; controlled rejoin without duplicate guard; crash produces a readable forensic point.

**Not claimed:** multi-route/host-routing, database consistency, unannounced network partitions, or a statistical recovery-time bound. Worker-loss was operator-initiated (documented fence path), not an unannounced partition. P0-4 (capture/point-wait failure injection) and full 10-trial timing distributions remain open in [PLAN.md §4](PLAN.md#4-recovery-regression-matrix).

### Demo video

Silent 1600×900 terminal replay of a real crash trial (2026-12-26): Monitor → Isolate with forensic `signal=6 increments=4` → replacement Monitor → route matches journal → point bounds `[45,45]` → guest counter restored to 45. Rendered from an `observe.py` asciicast with Terminal Studio; no sample or faked output.

## What works in the source tree

| Component | Implemented | Still to verify or build |
| --- | --- | --- |
| [aegis-core](crates/aegis-core/src) | Rust recovery engine, fake cluster, `vx` adapter, point retention and EC2 fencing | Live guest tunnel behavior, partial disk copy cleanup |
| [guardiand](crates/guardiand/src) | Single-workload discovery, durable phase journal, crash reports and verified cutover | Real controller interruption, worker isolation and rejoin |
| [trigger](crates/trigger/src) | Worker-side `WhoIs` lookup over gRPC and report forwarding | Service installation and identity checks on both workers |
| [aegis-agent](crates/aegis-agent/src) | Core-pipe catcher, identity polling and 5,000-event ring with optional bpftime filter | Restored core validation and kernel tracepoints |
| [demo-app](crates/demo-app/src) | HTTP counter held entirely in memory | Live comparison of acknowledged writes against restored state |

## Run the counter locally

With stable Rust and Cargo, run this from the repository root. This smoke test needs neither AWS nor Virtax.

```bash
AEGIS_DEMO_BIND=127.0.0.1:8080 cargo run -p demo-app
```

In another terminal, check health and change the counter.

```bash
curl -fsS http://127.0.0.1:8080/health
curl -fsS -X POST http://127.0.0.1:8080/increment
curl -fsS http://127.0.0.1:8080/state
```

A fresh process starts at zero. The first increment and subsequent read should both return `{"counter":1}`. Repeated reads leave the value unchanged. The deliberate crash endpoint is disabled by default. Enable it only in a private disposable guest with `AEGIS_DEMO_CRASH=true`.

## Build and test

The [CI workflow](.github/workflows/ci.yml) builds the workspace on Linux. For a local check with rustfmt and Clippy installed, run the following.

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --workspace --release
```

Follow the [bpftime build and local recorder test](bpf/flight-recorder/README.md) to run the optional userspace eBPF filter. The default build uses an equivalent Rust filter. To package the agent and counter, build Linux binaries compatible with the Debian Bookworm runtime, then run the image build from the same checkout.

```bash
docker build -f deploy/Dockerfile.demo-vm -t aegis-demo:dev .
```

Use the image inside a disposable Virtax guest. Its entrypoint changes kernel core-dump settings. Avoid running it as a privileged container on a shared host.

## Test on Virtax

Follow the [lab guide](deploy/LAB.md) for the process restart simulation, worker image, secret-backed host service and optional `ha.counter=true` restore check. The counter check blocks a cold boot and rejects healthy-looking restores outside the measured bounds.

Start with the [AWS preflight](PLAN.md#5-aws-test-cluster) and [manual restore test](PLAN.md#6-validation-gates). Keep the controller off during the manual test. Use one workload, one route and two workers with access to the same pool.

1. Make a private copy of [cluster.example.toml](deploy/cluster.example.toml). Set real addresses, storage and release information. Keep the release default for worker detection during baseline tests.
2. Configure `vx` on the control host. Check `vx node list`, `vx machine list --json` and `vx port list --json`. Record the public port resource ID separately from the TCP number.
3. In a private copy of [aegis.example.toml](deploy/aegis.example.toml), set both worker names, the guest network, the routed health URL and one route. Use the port resource ID in `routes.port`. For fencing, configure the actual region and worker instance IDs. See the [IAM requirements](PLAN.md#51-identity-and-networking) for the correct permission scopes.
4. For a controller startup check, use a lab with **no machines labelled** `ha=true`. Set a nonempty `AEGIS_TRIGGER_TOKEN` privately and leave `AEGIS_ADMIN_TOKEN` unset to disable manual fencing.

```bash
: "${AEGIS_TRIGGER_TOKEN:?set a private shared token}"
export AEGIS_TRIGGER_TOKEN
./target/release/guardiand --state-dir "$HOME/.aegis-lab" --config "$HOME/aegis.toml" --bind 127.0.0.1:9090
```

From another terminal, `curl -fsS http://127.0.0.1:9090/health` checks that the daemon answers. The endpoint does not verify cluster access. Inspect discovery logs separately. For worker integration, bind to the control host's private address and allow only the workers to reach the webhook. The trigger needs its worker socket, `AEGIS_GUARD_URL` and the matching token.

## Recovery protocol

```text
monitor → capture evidence when possible → isolate source → restore
        → probe guest tunnel → move route → verify ingress → retire old VM
```

The controller checks one labelled machine and one port. It uses `vx machine tunnel` for direct readiness and checks both route ownership and HTTP status after cutover. It acknowledges a crash after saving the report and waiting for the forensic point. Recovery then continues on a controller tick.

Use one persistent, private directory per cluster and workload. Inspect `state.json` for current ownership, checkpoint history, pending phase, cleanup IDs and the last 128 transitions. A second local writer is refused. On restart use the same directory and configuration. Keep fenced workers stopped until the original machine is confirmed retired. Never delete state to bypass an error.

A lost create response is reconciled by the candidate's operation label. If no unique matching machine exists the workflow stops advancing. Inspect the machine list, copied disks and the saved request before manual intervention. A lost route response is reconciled against the actual target. See [design sources and limitations](DESIGN.md).

## Recovery limits

- `ha=true` opts a machine into active management. `ha.interval` defaults to 10 seconds between iterations and `ha.keep` defaults to three healthy points. Capture time increases the actual interval.
- Restoring memory and disks can lose acknowledged writes after the selected checkpoint. External side effects can repeat. Open connections break and the guest may receive a new address.
- A disk-only boot loses the in-memory counter. Report it separately from memory restoration.
- The journal survives process restarts on local storage. The control and ingress host remains a single point of failure. There is no distributed lock or observe-only mode.
- No measured recovery time or data-loss guarantee is available yet. See the [test protocol](PLAN.md#9-measurement-and-evidence).

## License

[MIT](LICENSE)
