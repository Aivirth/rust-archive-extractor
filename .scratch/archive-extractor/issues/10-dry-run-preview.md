# 10 — Dry-run preview

Status: ready-for-agent
Depends on: 02

## Goal

Implement `--dry-run`: a read-only, line-oriented preview of what the tool would do, including format detection, output paths, verification tier, and source-deletion eligibility.

## Scope

- `src/dry_run.rs`.
- Force line output; never start the TUI.
- Print a table with columns:
  - archive path
  - detected format (`?` + error note when unreadable)
  - output path (root or file)
  - verification tier
  - delete eligibility (`yes`, `no (unverified)`, `no (header-only)`, `no (will keep)`), assuming a clean extraction
  - note/error for unreadable candidates
- Open archives only far enough to detect format and verification capabilities:
  - zip/7z/rar: magic/header
  - tar/tar.*: header
  - xz/zstd: stream check flag
  - gzip/bzip2: mandatory checksum
- Perform no writes: no directories, no temp files, no report, no deletion.
- Reject `--report` together with `--dry-run` (already in CLI).
- `--delete-source` shows the would-delete column but deletes nothing.
- Exit 0 if the scan succeeds, even when some candidates are unreadable; exit 2 only for fatal input errors.
- Tests for the table contents, no-write guarantee (compare directory trees), unreadable candidates, and deletion eligibility for every verification tier.

## Acceptance criteria

- [ ] `--dry-run` on a mixed folder lists every candidate and its output path.
- [ ] A plain tar shows `header-only` / `no (header-only)`.
- [ ] A checksum-less xz/zstd shows `no (unverified)`.
- [ ] A clean zip shows `yes` for deletion eligibility.
- [ ] An unreadable candidate shows a clear note and does not abort the table.
- [ ] No files or directories are created or modified.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- Extracting entries or verifying their contents.
- TUI preview mode.
- Report generation.

## References

- Spec §13, §18
