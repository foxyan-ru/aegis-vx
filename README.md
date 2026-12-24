# Aegis-VX

Self-healing checkpoint failover and eBPF flight recorder for [virtax](https://virtax.dev) microVMs.

## Overview

virtax machines run on workers (hypervisor hosts). When a worker fails, the machines on it cannot be started on another worker until that worker returns. Aegis-VX closes that gap and keeps evidence of what went wrong:

- **Checkpoint failover.** Takes rolling points (a snapshot of memory, CPU, devices and disks) of every machine labelled `ha=true`, waits until each point is ready, keeps only the most recent healthy ones, and removes older points. When a worker dies, it fences the dead worker, starts a replacement from the newest healthy point on a surviving worker, and routes the public port or host to it.
- **Crash recovery.** On a process crash, saves the failing moment as a forensic crash point before production rolls back to the newest healthy point.
- **Flight recorder.** An in-VM agent records kernel events (process exec/exit, signals, OOM victims, TCP state changes) into an in-memory ring of the last ~5,000 events, attached to every crash report.

Aegis-VX is **checkpoint failover, not zero-loss high availability**:

- Writes after the last healthy point are lost.
- Open connections drop; routing a port or host breaks connections already open through it.
- The replacement machine gets a new private address.
- Work done since the last point may be repeated.

## Architecture

| Component | Where it runs | Role |
| --- | --- | --- |
| `guardiand` | Cluster control instance | Watches protected machines, runs the checkpoint loop, makes failover decisions, fences dead workers, receives crash reports |
| `trigger` | Every worker, as a virtax host service | Authenticates crash reports from machines and forwards them to `guardiand` |
| `aegis-agent` | Inside each protected machine | eBPF flight recorder (Rust `aya`) and crash catcher |
| `demo-app` | Inside the protected machine | Stateful demo service (in-memory counter) with a crash endpoint |
| `aegis-core` | Library | Cluster abstraction, checkpoint retention, failover selection, fencing, labels and wire types |

Protected machines opt in with labels: `ha=true`, `ha.interval=<seconds>`, `ha.keep=<points>`.

## Repository layout

```text
crates/
  aegis-core/    shared library: cluster trait, failover policy, fencing, labels, protocol
  guardiand/     HA control daemon
  trigger/       worker host service
  aegis-agent/   in-machine recorder and crash catcher
  demo-app/      demo application
deploy/          cluster config example and demo VM image
chaos/           fault-injection scripts
bpf/             eBPF flight recorder (aya)
```

## Build and test

Requires a Rust stable toolchain with `rustfmt` and `clippy`.

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo build --workspace --release
cargo test --workspace
```

The eBPF crate under `bpf/` is built separately with nightly Rust and `bpf-linker`.

## Status

Under active development. The control-plane daemon, EC2 fencing, trigger WhoIs/forwarding, crash catcher and demo VM image are implemented. The `aya` eBPF flight recorder, live AWS validation and chaos measurements are still in progress.

## License

MIT
