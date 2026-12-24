#!/usr/bin/env bash
# Ask guardiand to fence a worker through EC2 StopInstances and wait until stopped.
# Usage: WORKER=worker-0 AEGIS_GUARD_URL=http://10.0.1.10:9090 AEGIS_ADMIN_TOKEN=... ./chaos/kill_worker.sh
set -euo pipefail
: "${WORKER:?set WORKER to the worker name, e.g. worker-0}"
: "${AEGIS_GUARD_URL:?set AEGIS_GUARD_URL to the guardiand base URL}"
: "${AEGIS_ADMIN_TOKEN:?set AEGIS_ADMIN_TOKEN to the guardiand admin token}"

curl -fsS --max-time 240 -X POST \
  -H "x-aegis-admin-token: $AEGIS_ADMIN_TOKEN" \
  "${AEGIS_GUARD_URL%/}/fence/$WORKER"
printf 'worker %s fenced\n' "$WORKER"
