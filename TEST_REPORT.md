# Aegis-VX live test report

## Overall result

**PASS** for the implemented live gates. **BLOCKED** for tests that require additional EC2 permissions or AWS Pricing access.

## Gate summary

| Gate | Result |
|---|---|
| Release and CI | PASS |
| Manual cross-worker recovery drill | PASS |
| Crash campaign | PASS (10/10) |
| Hang campaign | PASS (10/10) |
| Matrix B writer stress | PASS |
| Matrix C capture and poll matrix | PASS |
| Matrix D recovery-barrier fixture | PASS |
| Matrix E guest crash handling | PASS |
| Worker-loss / rejoin live test | BLOCKED (EC2 `StartInstances` not authorized) |
| Cost query | BLOCKED (Pricing API not authorized; estimate only) |
| Screen recording | NOT RUN |

## Crash and hang recovery

- Crash campaign: 10 trials, 10 valid `Crash` promotions, 10 recoveries, final counter 48.
- Hang campaign: 10 trials, 10 valid `Hang` promotions, 10 recoveries, final counter 58.

All crash and hang promotions restored the expected counter bounds and retained the pre-fault source. The observer verified every successful sample against the expected counter and rejected wrong counters.

## Matrix B

- 2200 writer requests.
- 2181 acknowledged rows.
- 19 uncertain rows.
- 26 acknowledged values were rolled back.
- Final counter: 2213.
- All 5 trials restored the expected bounds.

## Matrix C

- 20/20 capture/wait iterations reached a ready point.
- Running poll: 15000/15000 successful 20 ms polls.
- Stopped poll: 15000/15000 successful 20 ms polls.
- The recorded `started_utc` field is a mislabel; the actual running window is `first_ok_utc` to `last_ok_utc`, and the stopped window is `first_ok_utc` to `last_ok_utc`.

## Matrix D

Four pass items:
- one copy, one candidate, one route change, verified before retirement
- preserved 37 across failed capture, source reset and restarts
- lost copy and rejected create cleaned before bounded retry
- hidden committed machine adopted without duplicate creation

## Matrix E

PASS for guest crash handling. The disposable guest exposed the expected core pipe settings and produced a readable ELF core with resolved Rust application frames. The core is a post-restore replay core, not proof of a pre-capture core. Shared-library frame names in libc remain obscured without libc6-dbg.

## Cleanup

The disposable Matrix E machine, its boot disk, its isolated network, and the disposable counter-test machine with its boot disk were removed. The current production machine remains running.

## Blocked items

- Live worker-loss and rejoin tests are blocked because `ec2:StartInstances` is not authorized for the worker instance ARNs.
- The AWS Pricing API is not authorized, so the cost result is an estimate only.
- No screen recording was captured for this campaign.

## Methodology

- Faults were injected through the live app and trigger.
- Recovery required a healthy point, a copied disk, a route change, and a replacement machine.
- All metrics use the nearest-rank p95 rule; worst is the maximum.
- Internal IDs and private addresses were removed from the public evidence set.
