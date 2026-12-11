# Extract entries individually; commit only verified files

The `zip` crate's one-shot extraction aborts on the first bad entry and can leave partially written files, which is exactly the failure this tool exists to prevent. We therefore read each **Entry** through its own reader, write it to a temporary file inside the **Extraction root**, and rename it into place only after the entry has been read to completion and its checksum has verified; a failed entry leaves no final file. The **Source** is never rewritten to remove a bad entry, because rebuilding it risks losing the only recoverable copy.

## Considered Options

- One-shot archive extraction: simpler, but aborts the archive and leaves partial files.
- Rewriting the source archive without the bad entry: keeps extraction output clean, but destroys the original bytes and can lose data.
