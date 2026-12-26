#!/bin/sh
set -eu
cd /lab
echo '1/2  Application recorder | real demo-app and aegis-agent on loopback'
python3 -I recorder.py /lab/bin
echo 'PASS  32 increments, sampled events and crash endpoint disabled'
echo '2/2  Controller restart | real guardiand and simulated Virtax'
echo 'The simulator intentionally loses the first route response.'
python3 -I restart.py /lab/bin/guardiand
echo 'PASS  Local lab complete. No live VM, fencing or memory restore was tested.'
