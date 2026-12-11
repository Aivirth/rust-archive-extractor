# 04 — Zip backend

Status: ready-for-agent
Depends on: 03

## Goal

Implement the zip reader on top of the shared sink. This is the reference backend for per-entry recovery: one bad entry must never abort the archive.

## Scope

- `src/extract/zip.rs` implementing `ArchiveBackend`.
- Open with `zip::ZipArchive::new(File)`; a failure to open/enumerate is an archive-level `failed`.
- Iterate by index with `by_index` so a failed entry can be dropped and the next opened.
- Map metadata:
  - file/directory from `is_dir()`
  - size from `size()`
  - mode and symlink type from `unix_mode()`
  - mtime from `last_modified()`
  - raw name bytes on Unix via `name_raw()`
- Symlinks: detect `S_IFLNK`, read the target with a small cap (e.g. 4096 bytes), hand it to the sink for in-root validation; a larger target is skipped `unsafe-path`.
- On `io::copy` error (CRC mismatch, decompression error, unsupported method): abort the temp, record `crc`/`unsupported`/`io`, and continue with the next index.
- Encrypted entries are skipped as `encrypted`; do not prompt.
- Directory entries go through the sink and are excluded from file counts.
- Warn once if `has_duplicate_names()` is true.
- Verification: per-entry. `verification_complete` is true when every file entry read this run had its CRC verified; skipped/failed entries make the archive partial but do not crash it.
- `entries_total` counts file and symlink entries only.

## Tests

- Valid stored and deflated zip with nested directories extracts correctly.
- Corrupt one stored entry's payload: that entry is skipped, the other entry is written, status partial, source kept.
- Zip-slip entry `../evil`, absolute path, and backslash traversal are skipped with no outside writes.
- In-root symlink is created; out-of-root symlink is skipped.
- Duplicate names: later entry wins with a warning.
- Truncated central directory / unreadable file: failed archive, run continues.
- Resume: matching-size existing file is not rewritten; wrong size is rewritten; `--overwrite` rewrites.
- Non-UTF8 entry name on Unix round-trips as raw bytes.

## Acceptance criteria

- [ ] A zip with one corrupt entry extracts all other entries and reports exactly which entry was skipped.
- [ ] No partial file remains for the corrupt entry.
- [ ] The archive source is kept when the extraction is partial.
- [ ] Zip-slip and symlink escape attempts write nothing outside the extraction root.
- [ ] The backend unit/integration tests pass.
- [ ] fmt and clippy are clean.

## Out of scope

- Password decryption.
- Zipx-specific compression methods beyond what the `zip` crate supports.
- Multipart `.z01` sets.

## References

- Spec §5.1, §8, §9.1, §11
