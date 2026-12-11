# The verification tier decides clean extraction and source deletion

Formats differ in what they can prove: zip, 7z, and RAR verify entries; tar.gz/bz2/xz/zst verify the compressed stream; plain tar verifies only headers; some xz/zstd streams carry no checksum at all. We classify each archive's strongest available evidence as its **Verification tier**, and call an **Extraction** clean only when no **Entry** was skipped or failed and the tier is per-entry, or per-stream with a checksum that actually verified. Header-only and none never qualify, so plain tar sources are never deleted and checksum-less streams are treated as unverified. This deliberately leaves successfully extracted archives on disk; the alternative is deleting the only copy of data we cannot prove intact.

## Consequences

- `--delete-source` can leave archives behind even when extraction completed without visible errors.
- The TUI and the JSONL report must show verification status, not just success/failure.
- A future `--delete-source=force` may exist for users who accept deleting unverified sources.
