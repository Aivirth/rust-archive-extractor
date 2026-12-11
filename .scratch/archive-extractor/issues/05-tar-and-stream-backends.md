# 05 — Tar and stream backends

Status: ready-for-agent
Depends on: 03

## Goal

Implement plain tar, tar over gzip/bzip2/xz/zstd, and single-stream gzip/bzip2/xz/zstd. This ticket owns stream checksum detection and the rule that a stream error may end an archive but never the run.

## Scope

- `src/extract/tar.rs` for `.tar`, `.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`.
- `src/extract/stream.rs` for single-stream `.gz`, `.bz2`, `.xz`, `.zst`.
- `src/extract/checksums.rs`:
  - xz: parse the stream-flags byte; check IDs `0x00` none, `0x01` CRC32, `0x04` CRC64, `0x0A` SHA-256.
  - zstd: parse the frame-header descriptor; content checksum flag is bit `0x04`; skippable frames may be handled or rejected with a clear error.
- Tar:
  - Use `tar::Archive::entries()`.
  - Regular files, directories, symlinks through the sink.
  - Hard links, devices, FIFOs, sockets skipped as `unsupported`.
  - A header/iterator error stops the archive; earlier output remains and the source is kept.
  - After the iterator, drain the decoder to EOF to force the stream checksum. A checksum error fails the archive.
  - Plain tar is header-only: verification never completes, so a fully extracted tar is always `partial` / `UNVERIFIED`.
- Single-stream:
  - Decompress to a temp file in the destination directory, drain to EOF, verify the stream check, apply metadata, rename.
  - On failure, no final output file.
  - `entries_total = 1`; success is `entries_ok = 1`, failure is a failed archive with zero output.
  - Existing output file is resumed unless `--overwrite`.
- Verification:
  - gzip and bzip2 checksums are mandatory.
  - xz/zstd streams without a declared check are per-stream but incomplete.
  - tar.xz/tar.zst without a check are incomplete.
- Clear errors for truncated streams, bad headers, and unsupported compression.

## Tests

- Valid archives for every tar variant and every single-stream format.
- Corrupt tar file data: extraction succeeds silently; status partial with `verification_complete=false`; source kept.
- Corrupt tar header: archive stops, partial output remains, source kept.
- Corrupt tar.gz/bz2/xz/zst stream: checksum error, earlier output remains, source kept.
- Truncated stream: failed archive, no final single-stream output.
- Single-stream valid output file with stripped name; corrupt output leaves no file; resume and `--overwrite` behavior.
- xz `check=none` and zstd without content checksum: status partial, source never deleted.
- gzip/bzip2 single-stream clean: source deleted only with `--delete-source`.
- Compound suffix naming handled by ticket 02; assert the backends receive the right format.

## Acceptance criteria

- [ ] Every tar variant and single-stream format in spec §5.1 works on a valid fixture.
- [ ] A corrupt entry/stream never halts the run.
- [ ] Plain tar can never reach `clean`.
- [ ] Checksum-less xz/zstd can never delete their source.
- [ ] No partial final output file remains after a single-stream failure.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- tar hard-link preservation.
- Multi-member gzip files (concatenated streams) beyond what the decoder does naturally; document if unsupported.
- Exotic compression (lz4, lzip).

## References

- Spec §5.1, §8, §9.4, §9.5, §9.6, §10
