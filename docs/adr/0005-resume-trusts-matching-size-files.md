# Treat matching-size existing output as verified on resume

Resume must avoid rewriting work, but re-reading every existing file to verify its checksum would erase the benefit. The tool only commits a file after a full verified read and a rename, so a final file at the destination is assumed to be a prior commit; we compare its length with the entry's declared size to catch truncation or replacement and otherwise count it as satisfied. `--overwrite` forces a fresh read and verification.

## Consequences

- A same-size corruption or tampering in an existing destination file is trusted.
- `--delete-source` on a re-run trusts the prior run's verification.
- This keeps resume fast and makes a second run over an already-extracted batch delete-eligible.
