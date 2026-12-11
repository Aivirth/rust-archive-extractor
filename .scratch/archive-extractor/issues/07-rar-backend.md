# 07 — RAR backend

Status: ready-for-agent
Depends on: 03

## Goal

Add RAR support through the embedded UnRAR C++ library, behind a default-on `rar` feature, with honest best-effort recovery and the required license notice.

## Scope

- `Cargo.toml`:
  - `unrar = { version = "0.5.8", optional = true }`
  - `[features] rar = ["dep:unrar"]`, `default = ["rar"]`
- `src/extract/rar.rs`:
  - Open with `unrar::Archive::new(path).open_for_processing()`.
  - Read headers in a loop. End of archive is success.
  - Map entry metadata: filename, unpaved size, file CRC, Unix attributes, mtime.
  - Directories: create through the sink.
  - Symlinks identified by Unix attributes: read the target with a small cap, validate, create or skip.
  - Files: use `extract_to` on a temp path in the destination directory because the crate has no streaming reader. On success verify the size, apply mode/mtime, rename into place. On error remove the temp.
  - Encrypted entries are skipped; a header-encrypted archive fails.
  - A corrupt entry is a skipped entry when the library can continue; otherwise stop the archive as partial/failed and keep the source.
  - Multipart inputs are rejected/ignored by discovery; if one reaches the backend, fail with `unsupported`.
- Add `THIRD_PARTY_NOTICES.md` (or `NOTICE`) containing the UnRAR freeware license text and a note that the `unrar` crate is MIT/Apache-2.0.
- Test fixtures:
  - Copy small RARs from the `unrar` crate's published `data/` directory (`version.rar`, `solid.rar`, `crypted.rar`, `unicode.rar`) into `tests/fixtures/rar/` with attribution.
  - Create a corrupted copy by flipping bytes.
- Tests:
  - valid normal and solid archives extract correctly.
  - encrypted archive is skipped or failed without a prompt; source kept.
  - corrupt archive is failed/partial; run continues.
  - Unicode names round-trip.
  - symlink fixture if available.
  - feature-disabled build (`--no-default-features`) compiles and treats RAR as unsupported, without breaking other formats.

## Acceptance criteria

- [ ] RAR extraction works on the vendored fixtures.
- [ ] A corrupt RAR does not abort the run.
- [ ] Encrypted RAR does not prompt and keeps its source.
- [ ] The UnRAR license text ships with the docs.
- [ ] `cargo build` and `cargo build --no-default-features` both succeed.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- Multipart RAR.
- Password decryption.
- Creating RAR archives.

## References

- Spec §5.1, §8, §9.3, §19
- [UnRAR license](https://github.com/muja/unrar.rs/blob/master/unrar_sys/vendor/unrar/license.txt)
