# Run on Virtax

Use this guide only for disposable Linux hosts. To exercise the controller without a hypervisor use [the local lab](LAB.md). This procedure uses no cloud-specific APIs or accounts. You can test application failure with the worker still alive. Automatic recovery after an entire worker disappears requires a working fencer for that infrastructure.

For the original two-worker EC2 configuration, start with the [AWS guide](AWS.md). It supplies the S3 and fencing settings for the shared steps below.

## Host checks

The [upstream requirements](https://github.com/boxd-sh/virtax/tree/defc4b89c7bf02fb8206424f1e828d8444fabe9f#readme) specify KVM, a worker kernel of at least 6.17 and compatible headers for the Virtax module. Check the [installation guide](https://docs.virtax.dev/setup/install/servers.md) for the exact release you pin. Use matching x86-64 workers for the packaged images.

```sh
uname -mr
ls -l /dev/kvm
ls -ld "/lib/modules/$(uname -r)/build/"
ip -br addr
ip route show default
```

A VPS needs provider permission for nested virtualization and kernel modules. A visible CPU flag alone is insufficient. Verify the host module, boot a guest and capture a ready point on each worker. If that fails, use the [VPS simulation](LAB.md#ordinary-vps). Keep the API and service ports private. Use separate addresses for control and ingress in the two-worker template.

## One host

Start with the upstream [single-node configuration](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/installer/single-node.example.toml). Set the SSH destination, actual interface, addresses, release and file pool capacity. This layout runs control, ingress and worker-0 on one host. The local file pool has one copy. It cannot become a shared two-worker pool by adding another worker.

Use `workers = ["worker-0"]` in the private controller config. Use worker-0 for both placements in the manual drill. This tests recovery from an application failure on a surviving host. Losing the host also loses control, ingress and access to the pool.

## Two workers

Use two dedicated workers and a control/ingress host on a private network. Start with [cluster.example.toml](cluster.example.toml). Replace all addresses, SSH aliases, interface names and pool settings. The example uses an HTTPS S3-compatible endpoint for a privately operated object store. Supply the store's actual region, bucket, isolated prefix and credentials through the mechanism supported by the pinned installer. The [installer schema](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/installer/src/spec.rs) supports a private pool key with `id` and `secret`. Keep real values outside the checkout. Alternatively use a supported shared block target from the [multi-node example](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/installer/cluster.example.toml).

Workers must see the same pool. Verify this with a real cross-worker restore. Keep capacity on the destination for a second guest and disk copies. Never test a worker power-off with the generic configuration. The built-in fallback refuses to claim a fence.

## Install or reuse the cluster

Use [Virtax's installer](https://docs.virtax.dev/setup/install) and matching CLI for your selected release. Keep `cluster.toml` and its existing `.virtax-state/` in one private directory. For an existing cluster use its original operator context. Never bootstrap a second state directory against it.

For a new installation, inspect `virtax-install up cluster.toml --dry-run` before applying `virtax-install up cluster.toml`. Applying changes hosts. The dry run checks configuration. Verify actual service health separately.

```sh
vx node list --json
vx machine list --json
vx port list --json
vx point list --json
vx disk list --json
```

Check all placements and routes. Stop if an unexpected workload is present. Compare installed CLI flags with [upstream usage](https://github.com/boxd-sh/virtax/blob/defc4b89c7bf02fb8206424f1e828d8444fabe9f/cli/try/against) and [the adapter](../crates/aegis-core/src/vx.rs).

## Get the binaries

The [package job](../.github/workflows/ci.yml) runs after successful checks on main pushes and manual runs. Select an artifact for the exact source SHA. Extract the tarball into a private directory and run `sha256sum -c SHA256SUMS` there. Compare `release.json` with the repository, commit, recorder and run you selected. Verify both image digests and registry access before deploying. The package uses the Rust recorder.

Alternatively, build from the repo root on a compatible Linux x86-64 toolchain with a musl compiler and target. Use a builder compatible with the Debian Bookworm guest runtime.

```sh
cargo build --release --locked --workspace
cargo build --release --locked -p trigger --target x86_64-unknown-linux-musl
docker build -t aegis-trigger:lab -f deploy/Dockerfile.trigger .
docker build -t aegis-demo:lab -f deploy/Dockerfile.demo-vm .
docker run --rm --network none aegis-trigger:lab --version
docker run --rm --network none --entrypoint /usr/local/bin/aegis-agent aegis-demo:lab --version
```

Make the images available through a registry accessible to the workers. Record immutable image references. The demo image entrypoint configures the guest kernel. Only run that entrypoint inside the dedicated microVM.

## Manual restore first

Keep automatic management off. Use the CLI in the original private operator context. Set `DEMO_IMAGE` to the immutable guest image, `CLIENT_CIDR` to the authorized test client and `CTL_CIDR` to the controller's probe source. Use a private ingress range named `ports`. Check each result before continuing. Assign `NET`, `BOOT` and `M` in turn from the returned resource IDs.

```sh
vx network create --name counter-net --json
vx disk from-image "$DEMO_IMAGE" --name counter-boot --json
vx disk wait "$BOOT"
vx machine create "$BOOT" --name counter --on worker-0 --net "eth0=$NET" --wait --json
vx port allocate ports tcp --to "$M:eth0:8080" --from "$CLIENT_CIDR" --from "$CTL_CIDR" --json
```

Record the **port resource ID** as `PORT_ID` and the reachable base URL as `APP_URL`. Use the correct client and controller source addresses as observed by ingress. A new counter returns zero at `/state`. Execute the [37 → 42 → 37 drill](../PLAN.md#manual-restore-procedure). Check source isolation before starting a copy. For the single boot disk, read `BOOT_AT_POINT` from the point's `disks` entry named `boot`, then run `vx disk copy "$BOOT_AT_POINT" --name rehearsal-boot --json` and `vx disk wait "$COPY"` using the returned copy ID.

For a direct read of the restored guest before moving the route, use its new ID `M2`.

```sh
printf 'GET /state HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n' |
  timeout 10s vx machine tunnel "$M2" 8080
```

Require HTTP 200 and the captured value. Keep rehearsal and managed resources separate.

## Connect the worker trigger

Before testing guest crashes, create a dedicated secret in the Virtax secret store. Use the same nonempty trigger token in the private environment of the controller. Add a [host service](https://docs.virtax.dev/setup/services.md) to the private cluster configuration. Replace the image, secret reference, guest-visible address and private controller URL.

```toml
[[cluster.host_services]]
name = "aegis-trigger"
at = "10.64.255.200"
image = "registry.example.org/lab/aegis-trigger@sha256:REPLACE"
variables = { AEGIS_GUARD_URL = "http://10.0.1.10:9090", AEGIS_TRIGGER_TOKEN = { store = "sto_REPLACE", name = "aegis-token" } }
```

Review the installer diff before applying the service to every worker. Verify the worker socket and guest request to `http://10.64.255.200:7000/whois`. The returned `machine_id` must match the guest. Keep `AEGIS_TRIGGER_URL` aligned with the service. Agent statistics are on guest loopback port 9100. The trigger and controller use plain HTTP. Never expose the crash interface or trigger to the public internet.

## Controller setup

Use this step only after the manual drill. For a new dedicated workload, prepare a separate boot disk, machine and port. Add `--label ha=true --label ha.counter=true --label ha.keep=3 --label ha.interval=10` to the machine create command before first discovery. Enable `--env AEGIS_DEMO_CRASH=true` only for a deliberately isolated crash trial. The default demo disables that endpoint.

Copy [aegis.example.toml](aegis.example.toml) to a private directory. Set the actual workers, network ID, route device, port ID and health URL as reached from ctl. Leave provider fencing and the admin token unconfigured. The following uses a source build and an existing private environment. Set `PRIVATE_BIND` to the controller's private address with port 9090. For a listener-only smoke check use loopback and no protected workload.

```sh
umask 077
: "${AEGIS_TRIGGER_TOKEN:?configure the shared token privately}"
: "${PRIVATE_BIND:?set the private listener address and port}"
export AEGIS_TRIGGER_TOKEN
unset AEGIS_ADMIN_TOKEN
./target/release/guardiand --config "$HOME/aegis.toml" --state-dir "$HOME/.aegis-lab" --bind "$PRIVATE_BIND"
```

Run one controller. Reuse the same private state directory and configuration on restart. A successful `/health` checks the HTTP listener only. Verify `state.json`, machine placement and the actual route. Wait for three healthy ready points with the paused counter before testing recovery. Check the [P0 test results](../VALIDATION.md) for the exact revision before injecting faults.

## Cleanup

Stop the test writer and observer. Before dismantling a dedicated lab, stop the controller and reconcile its journal against the live inventory. Preserve uncertain resources and forensic points privately. Release only this rehearsal's routes, guests, copies and networks in dependency order. Check the final inventory against the baseline. Never delete shared storage or restart a stale writer to force cleanup.
