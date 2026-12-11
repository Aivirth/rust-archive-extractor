# 14 — TUI setup screen, manual start, and color theme

Status: done
Depends on: 11

## Goal

Make the TUI start in a **Setup screen** that requires explicit confirmation,
expose **Run options** with `ratatui-interact` widgets, and give the whole
interface a semantic ANSI-16 color theme.

## Scope

- `src/tui/setup.rs`, `src/tui/setup_ui.rs`: Setup state, scan preview, focus
  order, validation, folder picker, and rendering.
- `src/tui/theme.rs`: one semantic palette shared by custom widgets and
  `ratatui-interact` widgets, with a `NO_COLOR` variant.
- `src/tui/file_picker.rs`: directory picker wrapper around `FileExplorer`
  (the library has no directory-select mode).
- `src/tui/mod.rs`: optional sessions, setup-only mouse capture, scan/pending
  start orchestration, and the "stopping" transition.
- `src/engine.rs`: split scanning from `extract_scanned` so the TUI extracts
  exactly the confirmed candidate set.
- `src/tui/ui.rs`, `src/tui/app.rs`: dashboard theme, glyphs, issue severity,
  active Run options, and the new Setup/summary flow.
- Add `ratatui-interact = { version = "0.5.4", features = ["filesystem"] }`.
- README, GLOSSARY, ADR 0006, and third-party notices.

## Acceptance criteria

- [x] TUI starts on Setup; no extraction begins without Start.
- [x] Headless (`--no-tui`, non-TTY, `TERM=dumb`) still starts immediately.
- [x] Run options are editable: folder, recursive, overwrite, delete-source,
      jobs, report.
- [x] Manual scan preview, stale-preview invalidation, and zero-archive guard.
- [x] Folder picker selects a directory; files are context, not choices.
- [x] Every new run, including after a folder change, returns to Setup.
- [x] `r` during a run stops it and shows the stopping banner; no auto-start.
- [x] Exit `0` when no run was started; otherwise the latest run's outcome.
- [x] Setup-only mouse capture; dashboard keeps native text selection.
- [x] Semantic colors, status glyphs, issue severity, `NO_COLOR`.
- [x] Tests, fmt, clippy, and the existing integration suite pass.

## Out of scope

- Dry-run presentation in the TUI.
- A configuration file or in-app theme switching.
- Clickable archive rows in the dashboard.
- Per-entry retry actions.

## References

- ADR 0006 (`docs/adr/0006-tui-runs-require-confirmation.md`)
- Spec §14
