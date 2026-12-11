# 11 — TUI dashboard

Status: ready-for-agent
Depends on: 08

## Goal

Implement the ratatui dashboard described in spec §14: a passive progress view with archive table, detail pane, issues pane, pause/stop, help, and a completion summary.

## Scope

- `src/tui/mod.rs`, `src/tui/app.rs`, `src/tui/ui.rs`.
- Use `ratatui` 0.30 and `crossterm` 0.29.
- Initialize/restore the terminal with `ratatui::init`/`restore`; install a panic hook that restores before printing.
- Do not start the TUI when stdin or stdout is not a TTY, `TERM=dumb`, or `--no-tui`; fall back to ticket 08 headless output.
- Event loop: poll crossterm events (≈100 ms), drain engine events, update state, draw.
- Layout:
  - header with input folder, archive counts, progress bar, workers, run state
  - archive table with name, format, status, entries done/total, skipped
  - detail pane for the selected archive
  - issues pane with recent skips/errors
  - footer key hints
- Keys: `q`/`Esc`/`Ctrl-C` graceful stop (exit from summary), `p` pause/resume, arrows/`j`/`k` select, `PgUp`/`PgDn`/`Home`/`End`, `?` help.
- Status labels are textual (`PENDING`, `RUN`, `OK`, `UNVERIFIED`, `PARTIAL`, `FAILED`), not color-only.
- Summary overlay: counts by status, total entries, skipped/failed, deletions/keeps, report path, first 10 problems; stays until `q`.
- Terminal smaller than 70×18: centered “Terminal too small” message; the run continues.
- Fatal error: restore terminal, print the error to stderr, exit 2.
- Snapshot tests with `ratatui::backend::TestBackend` for running, paused, stopping, summary, help, too-small, and fatal states.
- Key-handling unit tests.

## Acceptance criteria

- [ ] The TUI renders all states in the snapshot tests.
- [ ] `q` stops gracefully and shows the summary; `q` again exits.
- [ ] `p` pauses and resumes the engine.
- [ ] Arrow keys select archives and update the detail pane.
- [ ] A long archive list scrolls without panicking.
- [ ] A small terminal shows the too-small message and keeps running.
- [ ] A panic restores the terminal before printing the panic.
- [ ] Non-TTY execution uses headless output and never enters raw mode.
- [ ] fmt, clippy, and tests are clean.

## Out of scope

- Mouse support.
- Per-entry prompts or retry actions.
- Theming/configuration.

## References

- Spec §14, §12
