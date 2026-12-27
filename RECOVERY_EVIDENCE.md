# Aegis-VX recovery evidence

## Evidence inventory

- `evidence/analysis/campaign_analysis.json`
- `evidence/trials/crash-hang.jsonl`
- `evidence/matrix-b/analysis.sanitized.json`
- `evidence/matrix-b/writer.jsonl`
- `evidence/matrix-c/captures-summary.sanitized.json`
- `evidence/matrix-c/summary.sanitized.json`
- `evidence/matrix-c/poll-running.sanitized.json`
- `evidence/matrix-c/poll-stopped.sanitized.json`
- `evidence/matrix-d/summary.json`
- `evidence/matrix-e/summary.sanitized.json`

## Sanitization

Internal Virtax IDs are replaced with the first 12 hexadecimal characters of the SHA-256 digest of the original ID. Private IP addresses and trigger URLs are redacted. JSON files are reformatted as indented JSON; JSONL files contain one JSON object per line. No raw controller log, core file, disk, VM, or private state copy is included.

## Provenance

- Release commit: `8a78cbe5101ecc5b4bb375042001048aae1a2211`
- Release version: `0.1.2`
- CI run: `52012825626`

- A sanitized copy is also available at `/home/ubuntu/aegis-evidence/sanitized/evidence` on the ctl host.

## Limitations

- The Matrix E core is a post-restore replay core, not proof of a pre-capture core.
- Shared-library frame names in libc are obscured without libc6-dbg.
- A full caller-identity failure/rejection path was not forced in Matrix E.
- Point capture ages are reported as lower and upper bounds because the controller records a checkpoint after the fault trigger starts.
- Live worker-loss and rejoin tests are blocked by missing EC2 `StartInstances` permission.
- No screen recording was captured for this campaign.
