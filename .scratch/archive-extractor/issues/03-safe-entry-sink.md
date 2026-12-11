# 03 — Safe entry sink: paths, temp commit, resume, metadata

Status: ready-for-agent
Depends on: 02

## Goal

Build the shared extraction sink that every backend uses. It is the single place where path safety, atomic file commits, resume semantics, metadata, counters, and cleanup live. No format-specific parsing belongs here.

## Scope

- `src/extract/mod.rs`:
  - `ArchiveBackend` trait: drive entries into an `EntrySink`, return an outcome (verification tier/complete, counts, archive-level error).
  - `EntrySink` API: `begin_file`, `begin_dir`, `begin_symlink`, `skip`, `commit`, `abort`, plus counters.
  - A `FakeBackend` test helper that yields synthetic entries.
- `src/extract/path.rs`:
  - Normalize `/` and `\`.
  - Reject absolute paths, drive prefixes, UNC paths, NUL, and any `..` component.
  - Drop `.` components and collapse duplicate separators.
  - Preserve raw bytes on Unix; lossy UTF-8 with warning on Windows.
  - Reject a path if any existing intermediate component is a symlink.
  - Validate symlink targets: relative and in-root only.
  - Safe directory creation component by component without following symlinks.
  - Refuse an extraction root that is a symlink.
- `src/extract/sink.rs`:
  - Resume: existing regular file with declared size → counted as resumed; size mismatch → re-extract.
  - `--overwrite` bypasses resume.
  - Directory-where-file conflict → skip `conflict`.
  - Temp file in the final directory via `tempfile`; read to EOF; verify written size; apply mode/mtime; rename into place.
  - On any error, temp file is removed and no final file appears.
  - File mode `mode & 0o777`, default `0o644`; strip setuid/setgid/sticky.
  - Directories created `0o755`; archived dir modes/mtimes applied at archive end, deepest-first.
  - Duplicate names: later wins with a warning; file/directory conflicts skip.
  - Track `root_created`; if all output entries are skipped and the root was created and is empty, remove it.
- Unit tests with synthetic entries for every safety and resume rule, including zip-slip, backslash traversal, absolute path, drive prefix, symlink intermediate, out-of-root symlink, duplicate overwrite, non-UTF8 path (Unix), wrong-size re-extract, `--overwrite`, and all-skipped cleanup.

## Acceptance criteria

- [ ] A synthetic entry `../evil` is skipped as `unsafe-path`; nothing is written outside the root.
- [ ] A synthetic entry `a\..\..\evil` is treated as traversal and skipped.
- [ ] A symlink target `../../etc/passwd` is skipped; `sub/target` inside the root is created.
- [ ] A file entry with an existing destination of the same size is not rewritten; a different size is rewritten.
- [ ] A failed read leaves no final file and no temp file.
- [ ] A symlink at the final path is replaced without following it; a symlink at an intermediate path skips the entry.
- [ ] Duplicate names produce one final file and a warning.
- [ ] An archive with only skipped entries leaves no newly created empty root.
- [ ] Modes and mtimes are applied as specified; setuid/setgid never survive.
- [ ] All tests pass under `cargo test`; fmt and clippy are clean.

## Out of scope

- Any real archive backend.
- Report/TUI output.
- Hard-link, device, FIFO, or socket handling beyond skipping them.

## References

- Spec §8 (extraction algorithm), §11 (safety), ADR 0001, ADR 0005
