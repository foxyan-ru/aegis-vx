# Run the lab without a cloud account

Choose the smallest environment that answers your question. Run commands from the repository root. Use a clean checkout of the revision you want to verify. These paths never require provider credentials.

| Environment | What you can demonstrate |
| --- | --- |
| Docker on a workstation or ordinary VPS | Recorder sampling and restart after a lost route reply |
| Native Linux | The same checks plus Rust unit tests and an interactive counter |
| [One Virtax host](VIRTAX.md#one-host) | Guest integration and same-host restoration with KVM |
| [Two Virtax workers](VIRTAX.md#two-workers) | Cross-worker restore with shared storage and confirmed source isolation |

## Docker

Use Docker Engine or Docker Desktop in Linux-container mode with BuildKit. Allow several gigabytes for a Rust toolchain, dependencies and compilation. On a small VPS, avoid concurrent builds during the timed checks. No need to install Rust, Python or Virtax on the host. Use a fresh checkout with LF line endings for Linux scripts.

```sh
docker build -f deploy/Dockerfile.lab -t aegis-vx:lab .
docker run --rm --network none --read-only --tmpfs /tmp:rw,exec,nosuid,nodev,size=32m --cap-drop=ALL --security-opt no-new-privileges aegis-vx:lab
```

The container runs without root. The simulator writes a temporary executable named `vx` and an isolated journal in the disposable tmpfs. The script launches all processes on loopback and exits after both checks. Repeat the run command to start clean. Remove the image afterward with `docker image rm aegis-vx:lab` if no longer needed.

**Success** requires both recorder and restart assertions and exit code zero. Look for sampled increments 16 and 32 in the test logic, then the restore audit at 37, exactly one copy, one candidate and one route change. The fixture generates a route error before a restart. Its second scenario also injects a failed forensic capture and unconfirmed stops. Look for `PASS — preserved 37 across failed capture, source reset and restarts`. The remaining scenarios check cleanup when a copy appears late and adoption when a create response is lost. Expect four restart scenario PASS lines. Any traceback, timeout or nonzero exit needs investigation. No actual guest, kernel event, provider stop or storage copy occurs.

**Troubleshooting**

- Missing Cargo files during build usually mean the builder ignored [the lab-specific context filter](Dockerfile.lab.dockerignore). Use BuildKit with the exact Dockerfile path. The root ignore file serves the separate guest image build.
- If an organization uses a TLS inspection proxy, use a trusted public CA bundle with `docker build --secret id=ca_bundle,src=/path/to/ca-certificates.crt -f deploy/Dockerfile.lab -t aegis-vx:lab .`. Keep TLS verification enabled.
- Permission denied starting the simulated CLI usually means temporary files cannot execute. Check the tmpfs flags above. Avoid privileged mode, the Docker socket, host network and host mounts.
- The [guest image](Dockerfile.demo-vm) changes kernel core settings inside a disposable VM. Never use it as the Docker lab entrypoint.

## Native Linux

Use a current stable Rust toolchain with Rustfmt and Clippy, a C linker, Python 3.10+ and an executable temporary directory. Leave TCP 8080 and 9100 and UDP 9101 free on loopback. Use a development host without active lab services. Keep Python assertions enabled.

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo build --locked --workspace --release
python3 -I tests/entrypoint.py
python3 -I tests/benchmark.py
python3 -I tests/recorder.py target/release
python3 -I tests/restart.py target/release/guardiand
```

Run [the additional bpftime checks](../bpf/flight-recorder/README.md) separately. Rebuild the default agent before repeating the Rust-policy test.

For a manual check, run `AEGIS_DEMO_BIND=127.0.0.1:8080 ./target/release/demo-app` with crash injection disabled. In a second shell run the following.

```sh
curl -fsS http://127.0.0.1:8080/state
curl -fsS -X POST http://127.0.0.1:8080/increment
curl -fsS http://127.0.0.1:8080/state
```

A fresh counter returns 0, 1 and 1. Stop the foreground process with Ctrl+C. This verifies HTTP behavior only.

## Ordinary VPS

Use an existing trusted SSH connection to a Linux VPS. In a private working directory clone the repository at the revision under test, then use the Docker or native commands above. No inbound application ports need to be opened. If the provider disallows containers, choose native Linux. For a manual counter test, run the curl commands in a second SSH session on the VPS.

A VPS with no usable KVM can still run both simulations. For real guests check [Virtax host requirements](VIRTAX.md#host-checks) first. Do not assume that a provider exposes nested virtualization, matching kernel headers or permission to load the host module.
