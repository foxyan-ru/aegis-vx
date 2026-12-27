# Aegis-VX live evidence

This directory contains the sanitized evidence set for the Aegis-VX v0.1.2 live recovery campaign.

## Files

- `analysis/campaign_analysis.json` - consolidated crash/hang trial analysis.
- `trials/crash-hang.jsonl` - one JSON object per crash/hang trial.
- `matrix-b/analysis.sanitized.json` - Matrix B trial and writer totals.
- `matrix-b/writer.jsonl` - raw writer request/ack stream.
- `matrix-c/captures-summary.sanitized.json` - Matrix C capture timings.
- `matrix-c/summary.sanitized.json` - Matrix C poll results.
- `matrix-c/poll-running.sanitized.json` - running poll result.
- `matrix-c/poll-stopped.sanitized.json` - stopped poll result.
- `matrix-d/summary.json` - Matrix D pass summary.
- `matrix-e/summary.sanitized.json` - Matrix E guest/core/debugger summary.
- `manifest.json` - file list with SHA-256 hashes and sizes.

## Sanitization

- Internal Virtax IDs are replaced by the first 12 hexadecimal characters of the SHA-256 digest of the original ID.
- Private IP addresses and trigger URLs are redacted.
- JSON files are reformatted as indented JSON; JSONL files contain one JSON object per line.
- No raw controller log, core file, disk, VM, or private state copy is included.

A sanitized copy is also available at `/home/ubuntu/aegis-evidence/sanitized/evidence` on the ctl host.

## Provenance

- Release commit: `8a78cbe5101ecc5b4bb375042001048aae1a2211`
- Release version: `0.1.2`
- CI run: `52012825626`
