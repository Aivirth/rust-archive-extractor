# 09 — JSONL report

Status: ready-for-agent
Depends on: 08

## Goal

Implement `--report PATH`: a durable, machine-readable record of every archive that started, written as JSONL while the run proceeds.

## Scope

- `src/report.rs`.
- On run start: resolve the path, create parent directories, create/truncate the file.
- One compact JSON object per archive, in completion order, matching spec §16 exactly:
  - `archive`, `output`, `format`, `status`
  - `verification_tier`, `verification_complete`
  - `entries_total`, `entries_ok`, `entries_resumed`, `entries_skipped`
  - `skipped[]` with `path`, `reason`, `detail`
  - `source_deleted`, `delete_error`, `error`
  - `started_at` (RFC3339 UTC), `duration_ms`
- Counts: directories excluded; `entries_total = entries_ok + entries_skipped`; `entries_resumed` is a subset of `entries_ok`.
- Flush per record so a crash preserves completed archives.
- A report write failure is fatal: stop the run, exit 2.
- Interrupted runs omit archives that never started.
- `--dry-run` and `--report` are rejected by the CLI; no report is written in dry-run.
- Unit tests for serialization and field invariants; integration tests parse the file and assert clean/partial/failed records and skipped details.

## Acceptance criteria

- [ ] A clean zip produces one line with `status=clean`, `verification_tier=per-entry`, `verification_complete=true`, and `source_deleted` reflecting the flag.
- [ ] A corrupt zip produces `status=partial` and the skipped entry with reason `crc`.
- [ ] A plain tar produces `status=partial`, `verification_tier=header-only`, `verification_complete=false`, `entries_skipped=0`.
- [ ] A failed archive produces zero counts and an `error` string.
- [ ] A deletion failure sets `delete_error` and leaves `source_deleted=false`.
- [ ] JSONL is valid and one object per line; paths are absolute; timestamps parse as RFC3339.
- [ ] A write failure aborts the run with exit 2.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- Human-readable report formats (CSV, pretty JSON).
- A run-level summary record.
- Appending to an existing report; each run truncates.

## References

- Spec §16, §13
