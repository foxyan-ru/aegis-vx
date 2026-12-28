# Aegis-VX recovery evidence

## Scope

This is the sanitized evidence set for the fresh 28 December 2026 live campaign. Earlier campaign evidence was removed from the tree and is not mixed into these results.

## Evidence inventory

- `evidence/README.md` - campaign summary, normalization and measurement notes.
- `evidence/campaign.json` - release metadata, scenario summaries, exclusions and timing aggregates.
- `evidence/manifest.json` - SHA-256 and size for every other file in `evidence/`.
- `evidence/console-stop/trials.jsonl` - one row per attempted console stop.
- `evidence/console-stop/observations/console-stop-{1,2,3}.jsonl` - observer rows, including invalid trial 1.
- `evidence/hang/trials.jsonl` - ten trial summaries, including trial 10's post-trial supplement.
- `evidence/hang/observations/hang-{1..10}.jsonl` - observer rows.
- `evidence/hang/aborted-setup-1.json` and `evidence/hang/observations/aborted-setup-1.jsonl` - excluded pre-trial setup failure.
- `evidence/data-loss/analysis.json` - ten-trial loss analysis, clusters, cross-checks and guardian restore-audit summaries.
- `evidence/data-loss/trials.jsonl` - ten integrated trial records with loss metrics joined in.
- `evidence/data-loss/writer.jsonl` - full sequential writer request and acknowledgement stream.
- `evidence/data-loss/reader.jsonl` - full separate reader stream.

## Sanitization

Internal Virtax IDs are replaced with the first 12 hexadecimal characters of the SHA-256 digest of the original ID. Worker names remain `worker-0` and `worker-1`. Private IP addresses and trigger URLs are redacted. JSON files are indented; JSONL files contain one JSON object per line. No raw controller log, core file, disk, VM copy, private state copy, credential or server path is included.

## Provenance

- Release commit: `8a78cbe5101ecc5b4bb375042001048aae1a2211`
- Release version: `0.1.2`
- CI run: `52012825626`
- Virtax version: `0.1.21`
- Topology: one control and ingress EC2 host, two worker EC2 hosts, shared S3 pool.
- Campaign dates: 27-28 December 2026.

## Core observations

- Crash: 10/10 recovered, all cross-worker. Lost acknowledged writes per outage were 89, 39, 80, 38, 14, 71, 99, 92, 99, 106; median 84.5, worst 106, total 727. The final floor 12,247 matches acknowledged and restored cross-checks.
- Hang: 10/10 valid cross-worker promotions. Nine observer recoveries had median 40,500.5 ms, p95 47,422 ms and worst 47,422 ms. Trial 10's controller promotion was valid at 49,157 ms but the observer timed out because its local tunnel failed; the post-trial check returned 2,224.
- EC2 console stop: 2 valid cross-worker recoveries in 3 attempts (55,078 ms and 34,156 ms). Trial 1 ended in observer timeout with no recorded promotion; trial 4 was declined.

## Limitations

- Rollback to an earlier checkpoint loses acknowledged writes made after that checkpoint. The observed 727 lost writes are part of the result, not a measurement error.
- Data-loss trial 6 was reconstructed after the phase-1 runner failed before appending its trial record; its `trigger_start_ns` is `null`, and no timestamp was invented.
- The reader stopped while the writer was still active; the controller's final state floor is authoritative for the final counter.
- Guardian restore-audit bounds are probe observations, not proof that every integer in the range existed at one instant.
- Observer recovery times start at the manual marker, not at a synchronized fault timestamp.
- Hang trial 10's observer timeout was caused by a local SSH tunnel failure, not by a failed controller promotion; it is excluded from timing statistics.
- Console-stop trial 1 is preserved as an invalid attempt and excluded from recovery counts; trial 4 does not exist. A graceful EC2 stop cannot establish network-partition or sudden power-loss safety.
- The single aborted setup attempt before Hang trial 1 exited with `rc=2` before fault injection and is excluded from trial counts.
- Controller restart, controlled rejoin, dedicated forensic replay and the earlier Matrix C/D/E suites were not rerun in this campaign.
- No screen recording was captured for this evidence set.
