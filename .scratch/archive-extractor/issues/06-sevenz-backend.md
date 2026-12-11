# 06 — 7z backend

Status: ready-for-agent
Depends on: 03

## Goal

Implement 7z extraction with block-aware recovery: a corrupt solid block is abandoned without aborting later independent blocks.

## Scope

- `src/extract/sevenz.rs` implementing `ArchiveBackend` with `sevenz-rust2` 0.27.
- Open the archive; `PasswordRequired` or a corrupt header is an archive-level failure.
- Iterate with `ArchiveReader::for_each_entries_with_decision`.
- Map entry metadata: name, size, directory flag, attributes (Unix symlink mode), mtime, `has_crc`/`crc`.
- For each entry:
  - directories: create through the sink; continue.
  - anti-items: skip silently, not counted.
  - symlinks identified by Unix attributes: read the target (small cap), validate, create or skip.
  - files: sink begin, copy to EOF, commit.
  - unsafe path: skip the entry and return `Continue` so later entries in the block still proceed.
  - read/CRC/decompression error: abort the temp, record the skip, return `EntryDecision::SkipBlock` so later independent blocks proceed.
- A block that cannot be initialized ends the archive as partial/failed.
- Count `entries_total` from file/symlink entries in the parsed archive. Entries in an abandoned block that the callback never sees count as skipped; the detailed list may contain a block-level note instead of every path.
- Verification: per-entry. Entries without a CRC make `verification_complete=false`.
- Encrypted headers fail; encrypted entries are skipped.
- Unsupported codecs: map to a skipped entry or archive failure depending on where the error occurs.

## Tests

- Valid non-solid 7z with multiple files.
- Valid solid 7z with multiple files.
- Corrupt a payload byte in a non-solid archive: only the affected entry is skipped, later entries are written.
- Corrupt a payload byte in a solid archive: the affected block is abandoned, later blocks are written, skipped count is correct.
- Entry without CRC (if constructible) yields incomplete verification.
- Truncated header / encrypted header: failed archive, run continues.
- Directory entries and in-root/out-of-root symlinks (if the writer/attributes allow).
- Resume and `--overwrite` through the shared sink.

## Acceptance criteria

- [ ] A corrupt 7z block does not abort the whole run.
- [ ] Later independent blocks are extracted after a block failure.
- [ ] Solid-block skipped counts are accurate even when individual paths are unavailable.
- [ ] No partial final file remains for the failed entry.
- [ ] The source is kept for partial/failed archives.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- Password decryption.
- 7z writing (only test fixtures may use the writer).
- Multipart `.7z.001`.

## References

- Spec §5.1, §8, §9.2, §10
