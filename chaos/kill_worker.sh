#!/usr/bin/env bash
# Force-stop a worker EC2 instance to test dead-worker failover and fencing.
# Usage: WORKER_INSTANCE_ID=i-... ./chaos/kill_worker.sh
set -euo pipefail
: "${WORKER_INSTANCE_ID:?set WORKER_INSTANCE_ID to the EC2 instance id of worker-0}"
aws ec2 stop-instances --instance-ids "$WORKER_INSTANCE_ID" --force
