# TUI runs start only after explicit confirmation

The TUI used to begin extracting as soon as it launched, mirroring headless mode. That made the dashboard passive but also meant a mistaken input folder or a forgotten `--delete-source` could start destructive work before the user had reviewed anything. We now show a **Setup screen** first: it holds the **Input folder** and **Run options**, can preview the scan on demand, and starts a **Run** only when the user confirms. Headless execution (`--no-tui`, a non-TTY, or `TERM=dumb`) still starts immediately; the TUI is the review path, headless is the automation path. Every new **Run** — including one started after changing the folder — goes through the setup screen. A fresh scan preview is the exact candidate set the confirmed **Run** will extract; a stale preview is discarded and Start scans again. The setup screen is the only confirmation, including for `delete-source`. Quitting before any **Run** starts exits `0`; otherwise the exit code reflects the most recent **Run**.

## Consequences

- The engine is split into scan and extract phases so the TUI can preview candidates and later extract exactly that set.
- `--dry-run` remains headless-only; the TUI has no dry-run presentation.
- The old change-folder prompt is gone; `r` opens the Setup screen and requires a new confirmation.
- The TUI is less convenient for unattended repeated runs, which is why headless keeps the old auto-start behavior.

## Considered options

- A modal "Start?" overlay on an auto-started dashboard: rejected because it leaves the extraction behind the modal ambiguous and gives no room for options.
- Auto-start after the first confirmation: rejected because it breaks the invariant for every later folder change.
- A second delete-source confirmation modal: rejected because the setup screen already exposes the destructive option at the moment of confirmation; the verification tier still protects unverified sources.
