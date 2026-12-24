#!/usr/bin/env bash
# Poll /state on the protected app until it answers.
# Usage: APP_URL=http://host:port ./chaos/poll_state.sh
set -euo pipefail
: "${APP_URL:?set APP_URL to the app base URL}"
while true; do
  if body=$(curl -fsS --max-time 2 "$APP_URL/state" 2>/dev/null); then
    printf '%s %s\n' "$(date -u +%H:%M:%S)" "$body"
  else
    printf '%s down\n' "$(date -u +%H:%M:%S)"
  fi
  sleep 1
done
