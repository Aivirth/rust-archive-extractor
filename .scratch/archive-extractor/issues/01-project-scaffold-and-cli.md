# 01 — Project scaffold and CLI contract

Status: ready-for-agent

## Goal

Create the Rust package, wire the CLI surface, and establish the exit-code and error-handling skeleton described in the spec. No scanning or extraction yet.

## Scope

- Create a Cargo package at the repo root named `archive-extractor`, edition 2024, `rust-version = "1.93"`, with both a library (`src/lib.rs`) and a binary (`src/main.rs`). Do not publish the crate.
- Add `.gitignore` with `/target`.
- Add the core dependency set from spec §19 except `unrar` (added by ticket 07):
  `clap` (derive), `serde` (derive), `serde_json`, `crossbeam-channel`, `tempfile`, `filetime`, `time` (formatting, parsing), `thiserror`, `anyhow`, `ctrlc`, `ratatui`, `crossterm`, `zip`, `sevenz-rust2`, `tar`, `flate2`, `bzip2`, `xz2` (static), `zstd`.
- Implement `src/cli.rs` with `clap`:
  - positional `<INPUT>`
  - `-r/--recursive`
  - `--overwrite`
  - `--delete-source`
  - `-j/--jobs <N>` (default computed later; the parser records `Option<NonZeroUsize>`)
  - `--no-tui`
  - `--report <PATH>`
  - `--dry-run`
  - `-h/--help`, `-V/--version`
- Validate in the CLI layer: input path exists and is a directory; `--dry-run` and `--report` are mutually exclusive.
- Define an `ExitCode` mapping: `0` clean, `1` completed with issues, `2` fatal. `main` prints fatal errors to stderr and returns the right code.
- Add a stub `run(config) -> Result<RunOutcome>` in `lib.rs` that returns a clean empty outcome; the engine replaces it later.
- Unit tests for argument parsing, defaults, conflicts, missing input, and `--jobs 0`.

## Acceptance criteria

- [ ] `cargo build` succeeds.
- [ ] `cargo run -- --help` lists every flag in spec §13.
- [ ] `cargo run -- /does/not/exist` prints a clear error and exits 2.
- [ ] `cargo run -- --dry-run --report x.jsonl /tmp` prints a conflict error and exits 2.
- [ ] `cargo run -- --jobs 0 /tmp` is rejected with a clear error.
- [ ] `cargo run -- /tmp` exits 0 with a “no archives found” placeholder message (real scanning arrives in ticket 02).
- [ ] `cargo fmt --check` and `cargo clippy -- -D warnings` pass.

## Out of scope

- Scanning, naming, extraction, TUI rendering, report writing.
- Adding `unrar`; ticket 07 owns the optional RAR dependency.

## References

- Spec §13 (CLI), §12 (exit codes), §19 (dependencies)
