# Aegis-VX live test report

## Overall result

Fresh campaign on 28 December 2026, release v0.1.2 (`8a78cbe5101ecc5b4bb375042001048aae1a2211`), CI run `52012825626`, Virtax 0.1.21.

- **PASS** for 10/10 Crash recoveries, 10/10 valid Hang promotions and cross-worker placement in the closed-loop scenarios.
- **PARTIAL** for EC2-console worker loss: 2 of 3 attempts recovered; trial 1 was invalid and trial 4 was declined.
- **OBSERVED DATA LOSS:** rollback to a checkpoint lost acknowledged writes in every Crash trial (median 84.5, worst 106, total 727 across 10,750 acknowledged requests).
- Controller restart, controlled rejoin, dedicated forensic replay and the earlier Matrix C/D/E suites were not rerun in this campaign.

## Gate summary

| Gate | Result |
|---|---|
| Release baseline (v0.1.2, `8a78cbe`, CI run `52012825626`) | PASS (recorded provenance and green CI) |
| Baseline checkpoint | PASS - three healthy points at `[2224,2224]` |
| Crash campaign | PASS - 10/10 recovered with valid cross-worker promotions |
| Hang campaign | PASS - 10/10 valid cross-worker promotions; 9/10 observer-completed |
| Cross-worker placement | PASS - every valid Crash, Hang and console-stop promotion changed workers |
| EC2 console worker stop | PARTIAL - 2/3 attempts recovered; trial 1 invalid; trial 4 declined |
| Lost acknowledged writes | OBSERVED - 10/10 Crash trials; median 84.5, worst 106, total 727 |
| Controller restart | NOT RERUN |
| Controlled rejoin | NOT RERUN |
| Matrix C/D/E and dedicated forensic replay | NOT RERUN |
| Screen recording | NOT RERUN |
| Cost query | NOT RUN |

## Crash series and data loss

- Ten trials, all recovered with valid `Crash` promotions on the other worker.
- Restored values: 2466, 2967, 3467, 3967, 4571, 5074, 10585, 10987, 11387, 11787.
- Lost acknowledged writes per trial: 89, 39, 80, 38, 14, 71, 99, 92, 99, 106.
- Aggregate: median **84.5**, worst **106**, total **727** over 10,750 acknowledged requests.
- Uncertain writer requests: 52 total, median 5, worst 7; reported separately and excluded from lost acknowledged writes.
- Cross-check: baseline `2224` + acknowledged `10750` - lost `727` = final floor **12247**, matching writer acknowledgement and controller final state.
- All ten guardian restore audits matched the reconstructed restored count and the plan target/candidate point and machine.

Trial 6 was reconstructed from the phase-1 runner output, `guardian.log`, `writer.jsonl` and the trial-7 continuation because phase 1 failed after recovery but before appending its trial record. Its trigger start timestamp is `null` and no timestamp was invented.

## Hang series

- Ten trials, all with valid cross-worker `Hang` promotions and expected counter bounds.
- Observer-completed recoveries: 9/10.
- Marker-to-recovery times for trials 1-9: 46906, 42937, 41094, 38703, 47172, 47422, 38468, 39907, 39265 ms.
- Median **40,500.5 ms**, nearest-rank p95 **47,422 ms**, worst **47,422 ms**.
- Trial 10: observer timed out after a local SSH tunnel stopped listening. The controller promotion was valid at 49,157 ms, and the post-trial check returned counter 2224 with three healthy points at `[2224,2224]`. Excluded from timing statistics.
- The aborted setup attempt before trial 1 exited with `rc=2` before fault injection and is preserved separately.

## EC2 console-stop series

- Three attempts; trial 4 was declined and has no observation file.
- Trial 1 (`worker-0` source) ended in observer timeout with no promotion recorded; preserved as invalid and excluded from recovery counts.
- Trial 2 (`worker-1` -> `worker-0`): valid, `[2213,2213]`, `fenced=true`, cleanup count 1 at promotion, **55,078 ms**.
- Trial 3 (`worker-0` -> `worker-1`): valid, `[2213,2213]`, `fenced=true`, cleanup count 1 at promotion, **34,156 ms**.
- Two valid samples do not support a robust p95 or latency claim.

## Method and limits

- Observer times start at the manual observer marker and end at the first of three consecutive valid post-promotion public responses; they are not fault-synchronized timings.
- The Crash series used one sequential writer and a separate reader. The reader stopped while the writer was still running, so the final controller state floor is authoritative.
- Recovery restores an earlier checkpoint, so acknowledged writes after that point can be lost. The measured loss is expected rollback behavior, not evidence of zero data loss.
- An EC2 console stop is a graceful stop initiated outside the controller. It does not establish network-partition or sudden power-loss safety.
- Internal IDs, private addresses, trigger URLs, server paths, raw logs, cores, disks, VM copies and private state copies are excluded from the public evidence.

## Evidence

- [Evidence guide](evidence/README.md)
- [Campaign metadata](evidence/campaign.json)
- [Manifest](evidence/manifest.json)
- [Benchmark results](BENCHMARK_RESULTS.md)
- [Recovery evidence index](RECOVERY_EVIDENCE.md)
