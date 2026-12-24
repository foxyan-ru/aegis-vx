#!/usr/bin/env bash
# Ask the demo app to die with SIGABRT so the crash path runs.
# Usage: APP_URL=http://host:port ./chaos/trigger_app_crash.sh
set -euo pipefail
: "${APP_URL:?set APP_URL to the app base URL}"
curl -fsS -X POST "$APP_URL/simulate-crash" || true
