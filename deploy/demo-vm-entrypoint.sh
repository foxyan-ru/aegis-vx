#!/bin/sh
set -u

{ printf '|/usr/local/bin/aegis catch %%P %%s %%e\n' > /proc/sys/kernel/core_pattern; } 2>/dev/null \
    || echo "aegis: could not set kernel.core_pattern" >&2
{ printf '4\n' > /proc/sys/kernel/core_pipe_limit; } 2>/dev/null \
    || echo "aegis: could not set kernel.core_pipe_limit" >&2

/usr/local/bin/aegis-agent &
agent_pid=$!
trap 'kill "$agent_pid" 2>/dev/null; exit 0' TERM INT

while true; do
    /usr/local/bin/demo-app || true
    sleep 1
done
