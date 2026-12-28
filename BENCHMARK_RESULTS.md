# Aegis-VX benchmark results

Fresh campaign: 28 December 2026 on release v0.1.2 (`8a78cbe5101ecc5b4bb375042001048aae1a2211`), CI run `52012825626`, Virtax 0.1.21, two workers with a shared S3 pool. Earlier campaign measurements were removed and are not part of these results.

## Crash recovery and acknowledged-write loss

- Trials: 10, all recovered with valid `Crash` promotions on the other worker.
- Baseline floor: 2224.
- Acknowledged requests: 10,750 across ten outage clusters.
- Uncertain requests: 52 total (per trial: 5, 5, 5, 5, 5, 5, 5, 5, 5, 7); median 5, worst 7. Uncertain requests are reported separately and excluded from lost acknowledged writes.
- Lost acknowledged writes per trial: 89, 39, 80, 38, 14, 71, 99, 92, 99, 106.
- Median lost acknowledged writes: **84.5**.
- Worst lost acknowledged writes: **106**.
- Best lost acknowledged writes: **14**.
- Total lost acknowledged writes: **727**.
- Restored values per trial: 2466, 2967, 3467, 3967, 4571, 5074, 10585, 10987, 11387, 11787.
- Final restored floor: **12247**, matching `2224 + 10750 - 727` and the final state reported by the controller.

No crash recovery latency distribution was measured in this campaign. Rollback loss is caused by restoring the last eligible checkpoint, not by an unexpected partial state.

## Hang recovery

- Trials: 10, all with valid `Hang` promotions on the other worker.
- Observer-completed recoveries: 9/10 (trials 1-9).
- Median marker-to-recovery: **40,500.5 ms**.
- p95 (nearest rank): **47,422 ms**.
- Worst: **47,422 ms**.
- Per-trial recovery times for trials 1-9: 46906, 42937, 41094, 38703, 47172, 47422, 38468, 39907, 39265 ms.
- Trial 10: observer timed out after a local SSH tunnel stopped listening. The controller promotion was valid at 49,157 ms with bounds `[2223,2223]`; a post-trial check returned counter 2224 with three healthy points. It is excluded from the timing statistics.
- One aborted setup attempt before trial 1 exited before fault injection and is excluded.

## EC2 console-stop recovery

- Attempts: 3 (trial 4 was declined).
- Valid recoveries: 2/3 (trials 2 and 3); both fenced the source worker and promoted on the other worker.
- Valid trial times: trial 2 **55,078 ms**, trial 3 **34,156 ms**.
- Descriptive median of the two valid trials: 44,617 ms; worst: 55,078 ms.
- No p95 or robust latency claim is made from two valid samples.
- Trial 1 ended in observer timeout with no recorded promotion and is excluded from recovery counts.

## Method

- Observer times are measured from the manual observer marker to the first of three consecutive valid post-promotion public responses. They include operator delay, detection, provider work, sampling and observation; they are not fault-synchronized latencies.
- Samples use a roughly 250 ms interval with a one-second HTTP socket timeout.
- p95 uses the nearest-rank rule; worst is the maximum. p95 is reported only where the valid timing sample count supports it.
- Full fields, bounds, exclusions and per-trial observations are in [evidence/README.md](evidence/README.md) and `evidence/`.
