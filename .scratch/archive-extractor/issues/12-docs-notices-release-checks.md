# 12 — Documentation, notices, and release checks

Status: ready-for-agent
Depends on: 01–11

## Goal

Make the tool understandable and the build reproducible: README, format/verification tables, deletion semantics, TUI keys, report schema, build requirements, third-party notices, and a clean full check.

## Scope

- `README.md`:
  - one-paragraph purpose and the corruption problem it solves
  - install/build instructions (Rust 1.93+, C++14 for RAR)
  - usage examples for TUI, `--no-tui`, `--dry-run`, `--report`, `--delete-source`
  - supported formats table with output shape and verification tier
  - the clean/deletion rules, including “plain tar sources are never deleted”
  - resume semantics and `--overwrite`
  - TUI keys and summary behavior
  - exit codes 0/1/2
  - report schema example
  - limitations and out-of-scope list from spec §3 and §20
- `THIRD_PARTY_NOTICES.md`:
  - UnRAR freeware license text (required when the `rar` feature is enabled)
  - note about the `unrar` wrapper being MIT/Apache-2.0
  - attribution for RAR test fixtures borrowed from the `unrar` crate
- Ensure `--help` text matches the README.
- Add a short `docs/` note only if the README would otherwise become unwieldy; do not duplicate the spec.
- Run and fix:
  - `cargo fmt --check`
  - `cargo clippy --all-targets --all-features -- -D warnings`
  - `cargo test --all-features`
  - `cargo test --no-default-features`
  - `cargo build --release`
- Do not change behavior in this ticket; only docs, notices, and lint fixes that do not alter semantics.

## Acceptance criteria

- [ ] README covers every user-visible behavior in the spec.
- [ ] The UnRAR license text and fixture attribution are present.
- [ ] `cargo fmt --check` passes.
- [ ] `cargo clippy --all-targets --all-features -- -D warnings` passes.
- [ ] `cargo test --all-features` and `cargo test --no-default-features` pass.
- [ ] `cargo build --release` produces a working binary.
- [ ] `archive-extractor --help` matches the documented flags.

## Out of scope

- Publishing to crates.io.
- CI configuration (no remote/host is specified).
- Choosing a project license; leave that decision to the user.

## References

- Spec §13–§20
