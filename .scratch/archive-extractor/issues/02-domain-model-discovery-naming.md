# 02 — Domain model, discovery, and output naming

Status: done
Depends on: 01

## Goal

Turn the CLI input into a deterministic list of candidates with a concrete output plan, using the format rules in the spec. This ticket owns all “what is a candidate and where does it go” decisions.

## Scope

- `src/model.rs`:
  - `Format` enum: zip, 7z, rar, tar, tar.gz, tar.bz2, tar.xz, tar.zst, gzip, bzip2, xz, zstd.
  - `VerificationTier`: per-entry, per-stream, header-only, none.
  - `ArchiveStatus`: clean, partial, failed.
  - `SkipReason`: crc, encrypted, unsupported, unsafe-path, conflict, io, other.
  - `EntryMeta`: relative path (raw bytes on Unix), kind (file/dir/symlink/special), size, mode, mtime, has_checksum.
  - `Candidate`: source path, detected format, output path, output kind (root/file), verification tier.
  - `OutputKind`: extraction root or output file.
- `src/scan.rs`:
  - Validate the input folder.
  - Top-level walk and `--recursive` walk without following directory symlinks.
  - Ignore symlinked files.
  - Extension allowlist and multipart ignore rules from spec §5.3.
  - Magic sniffing from spec §5.2, including gzip/bzip2/xz/zstd inner-tar detection by decompressing a small prefix.
  - Extension fallback when magic is inconclusive.
  - Ignore non-archive extensions even when magic matches.
  - Sort candidates lexicographically by absolute path.
  - Report unreadable files/directories as warnings, not fatal.
- `src/naming.rs`:
  - Longest known suffix stripping, compound suffixes, case-insensitivity.
  - Extensionless collision rule (`<basename>.extracted`).
  - Empty-stem fallback.
  - Single-stream output file naming.
  - Output collision detection and full-filename disambiguation per spec §7.3, including an output path that equals another candidate's source path.
- Tests for every rule in spec §5–§7, including `.docx` ignored, `.ZIP` accepted, multipart ignored, magic overriding extension, compound suffixes, collision disambiguation, and empty candidates.

## Acceptance criteria

- [ ] A folder with `photos.zip`, `photos.7z`, `notes.txt.gz`, `archive.tar.gz`, and `image.docx` yields the candidates and output plans described in spec §7, including `photos.zip.extracted/` and `photos.7z.extracted/` disambiguation.
- [ ] `--recursive` finds nested archives; without it, only the top level is scanned.
- [ ] A symlinked file is ignored; a symlinked directory is not followed.
- [ ] An extensionless file with zip magic is a candidate and gets `<name>.extracted/`.
- [ ] A `.zip` whose content is 7z is detected as 7z and still named after the `.zip` suffix.
- [ ] A `.tar.gz` whose inner payload is not tar is treated as a single-stream gzip only if the filename does not claim tar; a `.tar.gz` claiming tar but failing to parse fails later, not during scan.
- [ ] Output collisions are deterministic and never point two candidates at the same path.
- [ ] Unit tests cover every naming and detection rule.
- [ ] `cargo fmt --check` and `cargo clippy -- -D warnings` pass.

## Out of scope

- Opening archives beyond the small sniffing reads.
- Extracting anything.
- Dry-run table rendering (ticket 10).
- TUI.

## References

- Spec §5 (formats and detection), §6 (discovery), §7 (output layout and collisions)
