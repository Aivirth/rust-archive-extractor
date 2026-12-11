# 08 — Extraction engine, concurrency, and headless mode

Status: ready-for-agent
Depends on: 02, 03, 04

## Goal

Wire scanning, the backends, the worker pool, pause/stop, source deletion, exit codes, and line-oriented output into one run engine. The engine is format-agnostic; backends from tickets 04–07 plug into it.

## Scope

- `src/engine.rs`:
  - Build candidates from ticket 02 and dispatch them to `--jobs` workers.
  - Default jobs: `min(4, available_parallelism())`, minimum 1.
  - One archive per worker at a time; entries within an archive are sequential.
  - Event channel for `RunStarted`, `ArchiveStarted`, `EntryStarted`, `EntryFinished`, `ArchiveFinished`, `Warning`, `RunFinished`, `Fatal`.
  - Pause stops work between entries; resume continues. Stop stops scheduling, lets in-flight entries finish, marks unfinished archives partial, and keeps sources.
  - Source deletion immediately after a clean archive when `--delete-source` is set. Record deletion failures without changing the archive status.
  - `ErrorKind::StorageFull` is fatal: stop scheduling, abort temp writes, exit 2.
  - Catch panics per archive; convert to a failed archive and continue.
  - Determine exit code: 0 clean, 1 partial/failed/deletion failure/interrupted, 2 fatal.
  - Headless SIGINT via `ctrlc` sets the stop flag; exit 1 with a summary.
- `src/events.rs`: event and summary types shared by the engine, TUI, headless output, and report.
- `src/headless.rs`:
  - Start/finish lines per archive.
  - Skipped entries and warnings to stderr.
  - Final summary to stdout.
  - No TUI initialization.
  - `--no-tui` and automatic fallback are selected here; the TUI path is ticket 11.
- Integration tests with a fake backend and with the zip backend:
  - multiple archives, `--jobs 1` and `--jobs 4`
  - pause/resume and stop behavior
  - deletion matrix: clean deleted, partial kept, plain tar kept, delete failure recorded
  - exit codes 0/1/2
  - disk-full simulated with a failing writer (unit-level)
  - panic isolation
  - headless output format

## Acceptance criteria

- [ ] A folder with a mix of clean, partial, and failed archives completes with exit 1 and writes every good output.
- [ ] `--jobs 4` completes all archives without output collisions.
- [ ] Pause stops new entries; resume continues from the next entry.
- [ ] Stop leaves unfinished archives partial, keeps their sources, and exits 1 with a summary.
- [ ] `--delete-source` deletes only clean sources and records delete failures.
- [ ] Disk-full stops the run with exit 2.
- [ ] A worker panic becomes one failed archive; the rest continue.
- [ ] Headless output matches the format in spec §15.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- TUI rendering (ticket 11).
- Report JSONL writing (ticket 09).
- Dry-run table (ticket 10).

## References

- Spec §8, §10, §12, §13, §15
- ADR 0002
