#!/usr/bin/env bash
# Freeze the demo app inside its machine so probes fail (hang failover path).
# Usage: MACHINE=<machine name or id> ./chaos/trigger_hang.sh
set -euo pipefail
: "${MACHINE:?set MACHINE to the protected machine name or id}"
vx machine exec "$MACHINE" -- kill -STOP 1
