# Aegis-VX live evidence - 28 December 2026 campaign

This directory contains the sanitized evidence from the fresh live campaign run against the v0.1.2 release. Earlier campaign evidence was removed so the files below form one consistent evidence set.

## Results at a glance

- **Crash data-loss series:** 10/10 trials recovered with valid `Crash` promotions on the opposite worker. A single sequential writer issued 10,750 acknowledged requests and 52 uncertain requests across ten outage clusters. The restored counter rolled back acknowledged writes: median **84.5**, worst **106**, total **727**. Final acknowledged and restored floor: **12247** (`2224 + 10750 - 727`), matching `final_state.state_floor`.
- **Hang series:** 10/10 trials produced valid `Hang` promotions on the opposite worker. The observer completed 9/10 trials; trial 10's observer timed out after a local SSH tunnel stopped listening. The controller promotion for trial 10 was valid at 49,157 ms, and the post-trial check returned counter `2224` with three healthy points at `[2224,2224]`. The aborted setup attempt before trial 1 exited before fault injection and is not a trial.
- **EC2 console-stop series:** 3 attempts, 2 valid recoveries (trials 2 and 3) on the opposite worker with `fenced=true` and one cleanup entry. Trial 1 ended in an observer timeout with no promotion recorded; it is preserved as invalid and excluded from recovery counts. Trial 4 was declined and has no observation file.

## Files

- `campaign.json` - campaign metadata, release provenance, summaries, and exclusion notes.
- `console-stop/trials.jsonl` - one summary per attempted console stop.
- `console-stop/observations/console-stop-*.jsonl` - sanitized observer rows for trials 1-3.
- `hang/trials.jsonl` - one summary per hang trial, including trial 10's post-trial supplement.
- `hang/observations/hang-*.jsonl` - sanitized observer rows for trials 1-10.
- `hang/aborted-setup-1.json` and `hang/observations/aborted-setup-1.jsonl` - excluded pre-trial setup failure.
- `data-loss/analysis.json` - ten-trial data-loss analysis, cross-checks, clusters, and guardian restore-audit summaries.
- `data-loss/trials.jsonl` - integrated ten-trial records with the per-trial loss metrics joined in.
- `data-loss/writer.jsonl` - full sequential writer request/acknowledgement stream.
- `data-loss/reader.jsonl` - full separate reader stream.
- `manifest.json` - SHA-256 hashes and sizes for every other file in this directory.

## Normalization and sanitization

- Internal Virtax IDs are replaced by the first 12 hexadecimal characters of the SHA-256 digest of the original ID. Worker names remain `worker-0` and `worker-1`.
- The earlier worker-hash labels in observer files were normalized to the same worker names.
- Private IP addresses and trigger URLs are redacted.
- No raw controller log, core file, disk, VM copy, private state copy, credential, or server path is included.
- JSON metadata is indented; JSONL files contain one JSON object per line.

## Provenance

- Release commit: `8a78cbe5101ecc5b4bb375042001048aae1a2211`
- Release version: `0.1.2`
- CI run: `52012825626`
- Virtax: `0.1.21`
- Topology: one control/ingress EC2 host, two worker EC2 hosts, shared S3 pool.

## Measurement notes

- Data-loss classification uses consecutive uncertain writer rows to delimit the outage. `actual_restored = first_ack_after.ack - 1`; lost acknowledged values are acknowledged counter values above `actual_restored` through the last acknowledgement before the outage.
- Trial 6 of the data-loss series was reconstructed from the phase-1 runner output, `guardian.log`, `writer.jsonl`, and the trial-7 continuation because phase 1 failed after recovery but before appending the trial record. Its `trigger_start_ns` is `null`; no timestamp was invented.
- Reader rows stop while the writer was still running. The final controller state floor, not the last reader sample, is authoritative for the final counter.
- Observer recovery timings are measured from the manual observer marker to the first of three consecutive valid post-promotion public responses. They are not fault-injection timestamps.
- Hang trial 10's 49,157 ms is the controller-promotion time observed before the local tunnel failed; it is not included in the nine-trial recovery timing summary.
- The guardian restore-audit min/max range is an observation bound during the restore probe, not a guarantee that every integer in the range existed at one instant.
