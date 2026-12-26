# Virtax on AWS EC2 and S3

This is the optional AWS setup for the [live recovery trials](../VALIDATION.md#aws-lab-results) on Virtax 0.1.21. It restores the [original cluster plan](https://github.com/rainman456/aegis-vx/blob/fea2e3c768b2e299b122904a9dfe47bde0023b54/PLAN.md#L59-L113) with example addresses and SSH aliases. Use the [Docker lab](LAB.md) to check the controller without AWS, or [run Virtax on your own hosts](VIRTAX.md).

**Use a disposable lab.** The controller can power off a whole worker and remove guest disks. Check regional costs, set a budget alert and verify the Standard On-Demand quota for six vCPUs plus existing usage before provisioning. For an existing cluster, keep the original private installer directory, `cluster.toml` and `.virtax-state/` together. Never initialize a second installer state for the same cluster.

## 1. Match the topology

| Role | Original starting configuration | Example private address |
| --- | --- | --- |
| Control and ingress | One `t3.small` running Virtax control, ingress and `guardiand` | `10.0.1.10` primary and `10.0.1.11` secondary |
| `worker-0` | `m7i-flex.large`, Ubuntu 24.04 amd64, nested virtualization enabled | `10.0.1.20` |
| `worker-1` | Same instance type, image, CPU options and instance profile | `10.0.1.21` |
| Shared storage | Private general-purpose S3 bucket in the workers' region | Dedicated `aegis/data` prefix |

Keep all three instances in one VPC and subnet. This layout tests worker recovery within one availability zone. Control and ingress still share one failure domain. Check RAM and CPU credits on the small control host during recovery.

The [Virtax AWS guide](https://docs.virtax.dev/setup/install/aws.md) uses metal workers. For this nested setup, check [EC2 support](https://docs.aws.amazon.com/AWSEC2/latest/UserGuide/amazon-ec2-nested-virtualization.html) and confirm **nested virtualization is enabled** in the CPU options for each worker in the EC2 console. Require a guest boot on both workers and a real cross-worker restore before accepting a new installation.

## 2. Configure networking and instance roles

- Assign the secondary IPv4 address to the control host's network interface in EC2 and persist it in Ubuntu. Control binds to the primary address, ingress to the secondary. The port range uses the primary private address associated with the public IPv4 mapping. Verify both addresses and services after a reboot.
- Use a dedicated lab security group. Allow required Virtax TCP and UDP traffic between members. Restrict SSH to the installer and keep the control API (`7400`), controller (`9090`), trigger (`7000`) and agent statistics (`9100`) private. Verify package, registry, S3 and EC2 API connectivity.
- Prefer a private client path. For an external test, allow only the test client's address on the **allocated TCP port**. The original lab used `30080`. The example pool spans `30000–32767`. Keep the rest closed. The demo serves plain HTTP and its optional crash endpoint has no authentication.
- Require IMDSv2. Give both workers the same S3 instance profile. Grant `s3:ListBucket` on the bucket with a prefix condition and `s3:GetObject`, `s3:PutObject` and `s3:DeleteObject` on `arn:aws:s3:::BUCKET/aegis/data/*`. Keep S3 Block Public Access enabled. Exclude active pool objects from expiration rules.
- For EC2 fencing, give the **control host only** `ec2:DescribeInstances` on `*` and `ec2:StopInstances` scoped to the [two worker instance ARNs](https://docs.aws.amazon.com/service-authorization/latest/reference/list_amazonec2.html). Exclude the control host. The controller needs no permission to start instances. Prevent automatic restart or replacement of a fenced worker.

## 3. Check both workers

Verify noninteractive SSH and sudo from the installer. Run these read-only checks on each worker.

```sh
uname -mr
grep -m1 -wo vmx /proc/cpuinfo
ls -l /dev/kvm
ls -ld "/lib/modules/$(uname -r)/build/"
ip -br addr
ip route show default
sysctl net.ipv4.conf.all.rp_filter
```

Check x86-64, Linux 6.17 or later, matching kernel headers, VMX and usable KVM. Follow the [Virtax kernel guidance](https://docs.virtax.dev/setup/install/servers.md) for the pinned release. Recheck the running kernel after an upgrade and reboot. Verify loose reverse-path filtering (`net.ipv4.conf.all.rp_filter=2`) where required by [host services](https://docs.virtax.dev/setup/services.md). Use the actual default-route interface in place of `ens5`.

## 4. Install and verify Virtax

1. For a new cluster, copy [cluster.aws.example.toml](cluster.aws.example.toml) to a private `cluster.toml` outside the repository. Replace the SSH aliases, addresses, interfaces, bucket, prefix, S3 endpoint and region. The example uses `eu-north-1`. Keep both workers on the same pool. Pin the installer release and matching CLI. Record the effective `dead_after` timeout before changing it.
2. From the private directory, review `virtax-install up cluster.toml --dry-run` before applying `virtax-install up cluster.toml`. For an existing deployment, inspect the live inventory first. Follow the [cluster checks](VIRTAX.md#install-or-reuse-the-cluster), verify the Virtax module on both workers and confirm a guest can boot on each.
3. [Build or verify the binaries and images](VIRTAX.md#get-the-binaries). Record the source revision and image digests. With the controller off, follow the [manual restore procedure](VIRTAX.md#manual-restore-first) from worker-0 to worker-1. Capture at 37, advance to 42, isolate the source and verify 37 directly on the restored guest before routing. This rehearsal is separate from the reported crash result of 42.
4. [Install the trigger](VIRTAX.md#connect-the-worker-trigger) on both workers. Check guest identity and configure the same private `AEGIS_TRIGGER_TOKEN` on the controller. Keep keys, installer state, tokens, real configuration and evidence outside Git.

## 5. Configure the controller

Follow [controller setup](VIRTAX.md#controller-setup) using [aegis.aws.example.toml](aegis.aws.example.toml) as the private `aegis.toml` template. Set the managed workload's network ID, port resource ID and actual probe URL reachable from the control host. The resource ID and TCP port number are different values. Verify the route and three healthy points with a paused nonzero counter.

The template leaves EC2 fencing commented out. To enable it, verify the instance role, account, region and **two distinct worker IDs** against the EC2 console. Uncomment `ec2_region`, `[worker_instances]` and both entries together, replacing the placeholders. Match names to `vx node list --json` and private addresses. Never map the control instance. The [EC2 fencer](../crates/aegis-core/src/fence.rs) uses the control host's IMDSv2 credentials and waits for EC2 to confirm `stopped`.

The optional operator endpoint uses a separate `AEGIS_ADMIN_TOKEN` supplied privately to the daemon. The generic launch example unsets it. Only enable it for a controlled drill on an isolated network. Leaving it unset disables operator requests to `POST /fence/{worker}`. **Automatic fencing can still stop instances when EC2 is configured.**

## 6. Rejoin and cleanup

Before any [live trial](LIVE_TESTS.md), verify the [P0 regressions](../VALIDATION.md#regression-coverage) on the deployed revision. The [historical worker trial](../VALIDATION.md#other-observations) began with an authenticated operator fence request. For any future rejoin, verify the source is stopped, the survivor owns the route and the old guest cannot resume writing. If isolation is uncertain, keep the worker stopped.

Bring a fenced worker back under operator control in the EC2 console with the stale workload isolated. Confirm the worker returns to `alive`, the stale guest is retired, the cleanup queue drains and exactly one writer remains. Recheck public IPs after a stop and start.

Follow the [resource cleanup order](VIRTAX.md#cleanup). Remove temporary access rules and stop unused lab instances. Account for residual EBS volumes, S3 storage and public IPv4 charges. Preserve unresolved resources and private evidence until reconciled.
