# Delete a source only after a clean extraction

`--delete-source` is destructive, and the **Source** is often the only complete copy of an **Archive** whose entries were skipped. We delete a source immediately after its extraction only when the extraction is **Clean**; any **Skipped entry** or **Failed archive** keeps its source. This deliberately leaves corrupt archives on disk, so the user can inspect or repair them instead of losing them.

## Considered Options

- Delete after any extraction attempt: maximizes disk savings, but destroys the only recoverable copy of skipped entries.
- Delete all sources at the end of the **Run**: same data-loss risk, and delays feedback about which archives were kept.
