# Archive Extractor — Specification

Status: Confirmed design, ready for implementation
Date: 2026-12-11

Glossary: [GLOSSARY.md](../../GLOSSARY.md)
Decision records:

- [0001 — Extract entries individually; commit only verified files](../../docs/adr/0001-commit-only-verified-files.md)
- [0002 — Delete a source only after a clean extraction](../../docs/adr/0002-delete-source-only-after-clean-extraction.md)
- [0003 — Use per-format Rust backends](../../docs/adr/0003-per-format-rust-backends.md)
- [0004 — The verification tier decides clean extraction and source deletion](../../docs/adr/0004-verification-tier-governs-deletion.md)
- [0005 — Treat matching-size existing output as verified on resume](../../docs/adr/0005-resume-trusts-matching-size-files.md)

## 1. Problem

Extracting many archives in one go fails badly when one entry is corrupt: a typical unzip aborts the whole batch, leaves truncated files behind, and gives no clear way to skip the bad entry or resume. The user wants to scan a folder of archives, extract every archive into a folder named after it, skip corrupt entries instead of halting, resume safely after interruption, and optionally delete source archives once extraction is complete.

## 2. Success criteria

- Every candidate archive in the input folder is attempted; one corrupt entry or one failed archive never halts the run.
- A final output file is either complete or absent. No truncated final files.
- Re-running the same command resumes: existing files with the expected size are not rewritten.
- A corrupt entry is reported with enough detail to find it, and the source archive is kept.
- `--delete-source` deletes only archives whose extraction is clean and verified; everything else is kept.
- The TUI shows useful progress and failures while running, and a readable summary at the end.
- `--no-tui`, `--dry-run`, and `--report` make the tool usable from scripts.
- Exit codes distinguish a clean run, a run with issues, and a fatal error.

## 3. Non-goals

- No recursive extraction of archives found inside archives.
- No multipart archives (`.part1.rar`, `.7z.001`, `.z01`).
- No exotic containers (cab, iso, arj, lzh, cpio, rpm, xar, wim, dmg).
- No password prompting and no decryption; encrypted entries are skipped and header-encrypted archives fail.
- No rewriting or repairing source archives.
- No per-entry interactive prompts during a run.
- No central output directory; extraction always goes beside the source.
- No single-root unwrapping.
- No ownership, ACL, xattr, hard-link, or sparse-file preservation.
- No Windows-first behavior; Linux is the primary platform.

## 4. Vocabulary

The canonical terms are in [GLOSSARY.md](../../GLOSSARY.md). The distinctions that matter most:

- An **Archive** contains **Entries**; a corrupt *file inside* is a corrupt **Entry**.
- The **Source** is the archive file on disk; it is never modified.
- The **Extraction root** is the sibling folder named after the archive; a **Single-stream archive** instead produces an **Output file**.
- A **Resumed entry** is already present with the expected size and counts as satisfied. A **Skipped entry** was not written and makes the extraction not clean.
- A **Clean extraction** has no skips, no errors, and complete **Verification**.

## 5. Supported formats

### 5.1 Format table

| Format | Extensions | Output | Verification tier | Corruption behavior | Backend |
|---|---|---|---|---|---|
| zip | `.zip` | root | per-entry | skip bad entry, continue | `zip` 9.9 |
| 7z | `.7z` | root | per-entry / per-block | abandon bad solid block, continue later blocks | `sevenz-rust2` 0.27 |
| rar | `.rar` | root | per-entry | best-effort; a bad entry may end the archive | `unrar` 0.5.8 |
| tar | `.tar` | root | header-only | header error stops the archive; data corruption is undetectable | `tar` 0.4 |
| tar.gz | `.tar.gz`, `.tgz` | root | per-stream | stream error stops later entries | `tar` + `flate2` |
| tar.bz2 | `.tar.bz2`, `.tbz2`, `.tbz` | root | per-stream | as tar.gz | `tar` + `bzip2` |
| tar.xz | `.tar.xz`, `.txz` | root | per-stream if check present | as tar.gz | `tar` + `xz2` (static) |
| tar.zst | `.tar.zst`, `.tzst` | root | per-stream if content checksum present | as tar.gz | `tar` + `zstd` |
| gzip | `.gz` | output file | per-stream (mandatory CRC) | fail the file, keep source | `flate2` |
| bzip2 | `.bz2` | output file | per-stream (mandatory CRC) | fail the file, keep source | `bzip2` |
| xz | `.xz` | output file | per-stream if check present | fail the file, keep source | `xz2` (static) |
| zstd | `.zst` | output file | per-stream if content checksum present | fail the file, keep source | `zstd` |

### 5.2 Detection

Detection is by content first, extension second:

1. Read magic bytes:
   - zip: `PK\x03\x04`, `PK\x05\x06`, `PK\x07\x08`
   - 7z: `7z\xBC\xAF\x27\x1C`
   - rar: `Rar!\x1A\x07\x00` or `Rar!\x1A\x07\x01\x00`
   - gzip: `\x1F\x8B`
   - bzip2: `BZh`
   - xz: `\xFD7zXZ\x00`
   - zstd: `\x28\xB5\x2F\xFD`
   - tar: `ustar` at offset 257
2. Among candidates, zip, 7z, and RAR magic win over the extension. A file named `foo.zip` that is really a 7z is treated as 7z.
3. For gzip/bzip2/xz/zstd, a compound suffix (`.tar.gz`, `.tgz`, `.tar.bz2`, `.tbz2`, `.tbz`, `.tar.xz`, `.txz`, `.tar.zst`, `.tzst`) selects the tar variant. Otherwise, decompress a small prefix and check for a valid tar header; if present, treat as tar + stream; otherwise treat as single-stream.
4. If magic is absent or inconclusive, fall back to the extension.
5. A candidate that cannot be opened is a **Failed archive**, not a crash.

### 5.3 Candidate extensions

Longest suffix first, case-insensitive:

`.tar.gz`, `.tar.bz2`, `.tar.xz`, `.tar.zst`, `.tgz`, `.tbz2`, `.tbz`, `.txz`, `.tzst`, `.zip`, `.7z`, `.rar`, `.tar`, `.gz`, `.bz2`, `.xz`, `.zst`.

Multipart parts are ignored: `.z01`–`.z99`, `.r00`–`.r99`, `.001` and similar numeric parts, and `*.part<N>.rar`.

### 5.4 Out of scope

Exotic containers, multipart archives, nested archives, and password decryption are out of scope for v1. A candidate with an out-of-scope multipart suffix is ignored rather than failed.

## 6. Discovery

- The positional argument is the **Input folder**. It must exist and be a directory; otherwise exit 2.
- Default scan is top-level only. `--recursive` walks subdirectories.
- Recursive walks do not follow directory symlinks.
- Symlinked files are ignored; only regular files become candidates.
- A file is a candidate when:
  - its extension matches the allowlist in §5.3, or
  - it has no extension and its contents sniff as a supported archive.
- A non-archive extension is ignored even if the contents are a zip (so `.docx`, `.jar`, `.epub` are not extracted).
- Hidden files and hidden directories are included.
- Unreadable files and directories are reported as warnings and skipped; they do not abort the scan. A file with a known archive suffix is retained as a candidate with `cannot read archive` so the run and dry-run report a failed archive rather than silently dropping it.
- The candidate list is built entirely before extraction starts, sorted lexicographically by absolute path for deterministic output.
- An empty candidate list prints `No archives found` and exits 0 without starting the TUI.

## 7. Output layout and naming

### 7.1 Container archives

- `photos.zip` → sibling `photos/`.
- Compound suffixes are stripped from the longest match: `photos.tar.gz` → `photos/`, not `photos.tar/`.
- `photos.zip` that really contains 7z still becomes `photos/` (strip the recognized filename suffix, not the detected format's suffix).
- Archive paths are preserved literally inside the root. A zip containing a single `photos/` root produces `photos/photos/...`; there is no root unwrapping.
- An existing directory is merged into. Existing unrelated files are left alone.
- If the target path exists as a regular file or a symlink, the archive is **Failed**; nothing is overwritten outside the extraction logic.
- If stripping the suffix would make the extraction root equal the source path (an extensionless archive), use `<basename>.extracted/`.
- If the stripped name is empty (for example a file named `.zip`), use `<filename>.extracted/`.

### 7.2 Single-stream archives

- `notes.txt.gz` → sibling file `notes.txt`.
- `backup.tar.gz` is a tar archive, not a single stream.
- If the output path equals the source path (extensionless single-stream), use `<basename>.extracted`.
- If the output path exists as a directory, the archive is **Failed**.
- An existing output file is a **Resumed entry** (trusted prior commit) unless `--overwrite`.

### 7.3 Output collisions

Two candidates can resolve to the same output path, for example `foo.zip` and `foo.7z` both resolving to `foo/`. Extraction must never race two archives into the same root.

- During scanning, compute each candidate's output plan.
- If two or more candidates share an output path, or an output path equals another candidate's source path, every colliding candidate uses its full filename as the output name:
  - container: `foo.zip.extracted/`, `foo.7z.extracted/`, `foo.tar.gz.extracted/`
  - single-stream: `notes.txt.gz.extracted`, `notes.txt.bz2.extracted`
- A container's full-filename root always equals its own source file, which cannot coexist with the directory. The append rule below therefore applies immediately, producing the names above.
- If the disambiguated path still collides with a source path or another output, append `.extracted`; if it still collides, mark the candidate **Failed** with `output collision`.
- Collision detection uses exact path comparison. On case-insensitive filesystems, best-effort: cases that still collide are marked **Failed**.

## 8. Extraction algorithm

### 8.1 Per-archive flow

1. Open the archive and detect its format. If it cannot be opened or enumerated, mark it **Failed**. Do not create an extraction root.
2. Create the extraction root lazily when the first output path is needed. For a valid empty archive, create the empty root.
3. Enumerate entries. For each entry:
   - Read metadata: relative path, declared size, kind, mode, mtime, checksum availability.
   - Directories: create safely; they do not count toward `entries_total`.
   - Hard links, devices, FIFOs, sockets: skip as `unsupported`.
   - Symlinks: validate and create only if the target stays inside the extraction root; otherwise skip as `unsafe-path`.
   - Files: sanitize the path, check for resume, write to a temp file in the destination directory, read to EOF, verify size and checksum, apply metadata, rename into place.
4. Drain the stream where the format has an end-of-stream checksum; record whether verification completed.
5. Apply directory mtimes after all entries are written.
6. Determine the archive status and emit the result.
7. If `--delete-source` is set and the status is **Clean**, delete the source immediately.

### 8.2 Entry commit rules

- A file is written to a uniquely named temporary file in the same directory as its final path. The temp file must be on the same filesystem so the final rename is atomic.
- The temp file is removed on any read, checksum, size, or write error.
- The final path is created only by renaming a fully written and verified temp file.
- The number of bytes written must equal the declared uncompressed size (when the format declares one).
- Directory entries create directories only; they are not written as files.
- Symlink entries are created as symlinks, never as regular files, when supported.

### 8.3 Resume and overwrite

- Without `--overwrite`, an existing regular file at the destination is a **Resumed entry** when its size equals the entry's declared uncompressed size. It is counted as OK and is not rewritten.
- A size mismatch means the file is re-extracted (temp + verify + rename).
- If the destination is a directory where a file entry expects a file, skip the entry as `conflict`.
- If a final path component is a symlink, the rename replaces the link itself; it never follows it. Intermediate symlink components make the entry `unsafe-path`.
- `--overwrite` always re-extracts; it does not trust existing files.
- For a single-stream archive, an existing output file counts as resumed; `--overwrite` re-extracts.
- The resume trust rule is recorded in [ADR 0005](../../docs/adr/0005-resume-trusts-matching-size-files.md).

### 8.4 Status determination

- **Clean**: every output entry was written or resumed, no entry was skipped, no extraction error occurred, and verification is complete.
- **Partial**: at least one output entry was written or resumed, but the extraction is not clean (a skipped entry, a stream/archive error after output started, or incomplete verification).
- **Failed**: nothing was written, or the archive could not be opened/enumerated, or the extraction root could not be created.
- A fully extracted plain tar is **Partial** with `verification_complete=false` and `entries_skipped=0`; the TUI displays it as `UNVERIFIED`.
- If every output entry was skipped and the tool created the extraction root, remove the root if it is empty. Leave a pre-existing root alone.
- A stop request during an archive leaves it **Partial** and keeps its source.

## 9. Backend behavior

### 9.1 zip

- Use `zip::ZipArchive`; process entries by index so a bad entry can be dropped and the next one opened.
- A CRC mismatch or decompression error on an entry is a **Skipped entry**; continue with the next index.
- Password-protected and unsupported-compression entries are skipped (`encrypted`, `unsupported`).
- Directory entries and Unix symlinks are handled through the shared sink. Symlink targets are read from the entry data and validated.
- Use raw name bytes on Unix for non-UTF8 names.
- Duplicate names: later entry wins; emit a warning.
- `by_index`/enumeration failure is an archive-level error.

### 9.2 7z

- Use `sevenz-rust2`'s `for_each_entries_with_decision`.
- On a read/CRC/decompression error inside an entry, abort the entry and return `EntryDecision::SkipBlock`; later independent blocks continue.
- Entries in the abandoned solid block that the callback never sees are counted as skipped; the detailed list may contain only the triggering entry and a block-level note.
- A block that cannot be initialized ends that archive (partial or failed).
- Skip anti-items. Handle directories and Unix symlinks where attributes identify them.
- Entries without a CRC make verification incomplete.
- Encrypted headers fail the archive; encrypted entries are skipped.
- Unsupported codecs are archive-level failures or skipped entries depending on where the error occurs.

### 9.3 rar

- Behind the default `rar` feature; use `unrar` 0.5.8 with the embedded UnRAR C++ source.
- Reject multipart inputs during discovery.
- Use `extract_to` into a temp file inside the destination directory, because the crate does not expose a streaming reader. On success, verify the reported size, apply metadata, and rename. On error, delete the temp file.
- Per-file CRC is verified by the unrar library.
- A corrupt entry is a **Skipped entry** when the library can continue; otherwise the archive becomes **Partial** or **Failed** and its source is kept.
- Encrypted entries are skipped; header-encrypted archives fail.
- Symlinks identified by Unix attributes are read (small target) and validated; otherwise they are extracted as files.

### 9.4 tar

- Use `tar::Archive::entries()`.
- The tar crate validates 512-byte header checksums. It does not checksum file data.
- A header/iterator error stops the archive; earlier output remains, status **Partial** or **Failed**, source kept.
- File data corruption is undetectable; verification tier is header-only and the extraction can never be **Clean**.
- Hard links are skipped as `unsupported` in v1. Devices/FIFOs/sockets are skipped.
- Symlinks are validated and created in-root.

### 9.5 tar + stream

- Wrap the file in the appropriate decoder (`flate2::read::GzDecoder`, `bzip2::read::BzDecoder`, `xz2::read::XzDecoder`, `zstd::stream::read::Decoder`).
- After the tar iterator finishes, drain the decoder to EOF to force end-of-stream checksum verification. A checksum error fails the archive.
- gzip and bzip2 checksums are mandatory. xz check type is parsed from the stream header; `none` means verification incomplete. zstd content checksum is parsed from the frame header; absent means verification incomplete.
- A stream error stops later entries; earlier output remains and the source is kept.

### 9.6 single-stream

- Decompress to a temp file in the destination directory, drain to EOF to verify the stream checksum, apply metadata, rename.
- There is exactly one output entry. On failure no final file is left.
- Verification is per-stream when a checksum is present (gzip/bzip2 always; xz/zstd if declared), otherwise incomplete.
- An existing output file counts as resumed; `--overwrite` forces re-extraction.

## 10. Verification and source deletion

### 10.1 Tiers

- **Per-entry**: zip, 7z, rar. Complete only when every output entry had a checksum and it passed. 7z/RAR entries without a checksum make it incomplete.
- **Per-stream**: tar.gz/bz2 always; tar.xz/zst and single-stream xz/zst only when the stream declares a check. Complete only when the end-of-stream check passed.
- **Header-only**: plain tar. Never complete.
- **None**: a format or stream that provides no usable evidence.
- Resumed entries are trusted per [ADR 0005](../../docs/adr/0005-resume-trusts-matching-size-files.md).

### 10.2 Deletion rules

- `--delete-source` is off by default.
- When on, delete a source immediately after its archive reaches **Clean**.
- Keep the source for every **Partial** or **Failed** archive.
- Plain tar sources are never deleted.
- xz/zstd streams without a declared check are never deleted.
- A delete failure is recorded as `delete_error`, keeps the source, sets `source_deleted=false`, and makes the run exit 1. It does not change the archive's **Clean** status.
- There is no `--delete-source=force` in v1.

## 11. Safety

### 11.1 Path sanitization

- Treat both `/` and `\` as separators before validation.
- Reject absolute paths, drive prefixes (`C:`), UNC paths, NUL bytes, and any `..` component.
- Ignore `.` components and collapse duplicate separators.
- Reject an entry whose path is empty or escapes the extraction root after joining.
- On Unix, preserve raw non-UTF8 name bytes. On Windows, decode lossily and warn.
- Reject an entry if any existing intermediate component of its destination is a symlink.
- The extraction root itself must never be a symlink; fail the archive if it is.

### 11.2 Symlinks

- Create a symlink only when its target is relative and, after normalization, stays inside the extraction root.
- Absolute targets and targets with `..` that escape the root are skipped as `unsafe-path`.
- Never follow an existing symlink while creating directories or writing files.
- On Windows, skip symlink entries as `unsupported`.

### 11.3 Other rules

- Duplicate entry names: the later entry wins, with a warning; a file/directory type conflict skips the later entry.
- Special files (hard links, devices, FIFOs, sockets) are skipped as `unsupported`.
- File mode is `mode & 0o777`; setuid/setgid/sticky bits are stripped. Default is `0o644` for files.
- Directories are created with mode `0o755`; archived directory modes and mtimes are applied after extraction, deepest-first.
- File mtimes are applied before the rename. Ownership is not preserved.
- Source files are never rewritten, truncated, or modified.
- The tool never deletes or overwrites files outside an extraction root or output file path.

## 12. Concurrency and lifecycle

- Scanning is single-threaded and completes before extraction starts.
- Extraction runs across archives with `--jobs N` workers. Default: `min(4, available_parallelism())`.
- Entries within one archive are processed sequentially. Two archives never share an extraction root (§7.3).
- Each worker sends progress events to the coordinator; the coordinator updates the TUI, writes the report, and applies source deletion.
- Pause stops work between entries. Resume continues. An archive paused mid-way stays **Partial** only if the run ends before completion.
- A stop request (TUI `q`/Ctrl-C, or headless SIGINT) stops scheduling new archives, lets in-flight entries finish, marks unfinished archives **Partial**, keeps their sources, and shows the summary. Exit 1.
- A second stop request may terminate immediately; temp files are left for the next run to replace. The terminal must still be restored.
- Disk-full (`ErrorKind::StorageFull`) is fatal: stop scheduling, abort in-flight temp writes, print the summary, exit 2.
- A panic inside a worker is caught and converted into a **Failed archive** for that archive; the run continues. The panic message goes to the report and stderr.
- Report-write failure is fatal (exit 2).
- Unstarted archives after an interrupted run are not reported as failures; the summary states how many were not started.

## 13. CLI

```
archive-extractor [OPTIONS] <INPUT>

Arguments:
  <INPUT>  Folder to scan for archives

Options:
  -r, --recursive        Scan subdirectories (default: top level only)
      --overwrite        Re-extract entries even when a matching file exists
      --delete-source    Delete each source after a clean extraction
  -j, --jobs <N>         Parallel archives, N >= 1 (default: min(4, CPUs))
      --no-tui           Line-oriented output instead of the TUI
      --report <PATH>    Write one JSON object per archive to PATH (JSONL)
      --dry-run          Show what would be done; write nothing
  -h, --help             Print help
  -V, --version          Print version
```

Validation:

- `INPUT` must exist and be a directory. Otherwise exit 2.
- `--jobs 0` is an error. Values above the candidate count are allowed.
- `--dry-run` and `--report` together are an error (dry-run writes nothing).
- `--dry-run` forces line-oriented output; the TUI is never started.
- `--delete-source` with `--dry-run` shows the would-delete column but deletes nothing.
- There is no config file; flags are the whole interface.
- `--help` and `--version` exit 0.
- If stdin or stdout is not a TTY, or `TERM=dumb`, the TUI is not started and line output is used even without `--no-tui`.

Exit codes:

- `0`: run completed, every archive clean (or no candidates; or successful dry-run).
- `1`: run completed with at least one partial/failed archive, a failed source deletion, or an interruption.
- `2`: fatal error (invalid input, report failure, disk full, terminal failure, internal error).

Examples:

```
archive-extractor ~/Downloads/incoming
archive-extractor --recursive --jobs 8 --delete-source ~/archives
archive-extractor --no-tui --report failures.jsonl ~/archives
archive-extractor --dry-run ~/archives
```

## 14. TUI

### 14.0 Setup screen

The TUI opens on a **Setup screen**; no archive is extracted until the user
presses Start. Headless execution (`--no-tui`, a non-TTY, or `TERM=dumb`) skips
the setup and starts immediately. Every new **Run** — including one started
after changing the folder — returns to setup and requires a new confirmation.

The setup exposes the **Run options** (input folder, recursive, overwrite,
delete-source, jobs, report path), validates input, jobs, and report errors
inline, and has a manual Scan preview. A fresh preview is the exact candidate
set the confirmed **Run** extracts; a stale preview is discarded and Start scans
again. The folder picker chooses a directory; files are context, not choices.
Delete-source shows a warning but needs no second modal. See ADR 0006 and issue
14.

### 14.1 Layout

```
┌ Archive Extractor ─ /data/incoming ──────────────────────────────┐
│ Archives 12/57   Entries 1,234   Skipped 3   Failed 1            │
│ [██████████░░░░░░░░░░] 34%   workers 4   running                 │
├──────────────────────────────┬───────────────────────────────────┤
│ > photos.zip      RUN 120/340│ photos.zip                        │
│   docs.7z         OK  400/400│ zip · /data/incoming/photos       │
│   backup.tar.gz   FAIL 50/900│ current: img/0007.jpg             │
│   ...                        │ 120 ok · 3 skipped                │
│                              │ ───────────────────────────────── │
│                              │ img/0007.jpg  CRC mismatch        │
│                              │ img/0008.jpg  encrypted           │
├──────────────────────────────┴───────────────────────────────────┤
│ q quit · p pause · ↑/↓ select · ? help                           │
└──────────────────────────────────────────────────────────────────┘
```

- Header: input folder, archive counts, overall archive progress, worker count, run state, and the active Run options.
- Archive table: archive name, format, status, entries done/total when known, skipped count. The format column is dropped when the table is too narrow; the detail pane still shows it. Selection follows the arrow keys.
- Detail pane: errors first, then source path, output path, verification tier and completeness, ok/resumed/skipped counts, current entry, deletion state, and duration.
- Issues pane: the most recent skipped entries and archive errors, with reason, path, and severity coloring.
- Footer: key hints.
- Status labels are textual (`PENDING`, `RUN`, `OK`, `UNVERIFIED`, `PARTIAL`, `FAILED`), each with a glyph, not color-only.
- Colors are semantic ANSI-16 roles; `NO_COLOR` disables color while keeping glyphs, bold, and reverse video.
- If the terminal is smaller than 70×18, show a centered "Terminal too small" message and keep the run going.
- Mouse capture is enabled on the Setup screen and folder picker only; the dashboard keeps native terminal text selection.

### 14.2 Keys

Setup:

- `Tab` / `Shift+Tab`: move focus.
- `Space` / `Enter`: toggle or activate the focused control; Enter in a text field moves focus.
- `Ctrl+Enter`: start from any field where the terminal reports the modifier.
- `F5`: scan preview.
- `Esc`: cancel a scan/picker/help, then return to the summary or quit.
- `Ctrl+Q`: quit from any field.
- `?`: help overlay.

Run:

- `q`, `Esc`, `Ctrl-C`: graceful stop; on the summary screen, exit.
- `r`: stop if needed and open the Setup screen again.
- `p`: pause/resume.
- `↑`/`↓`, `j`/`k`: select an archive.
- `PgUp`/`PgDn`, `Home`/`End`: scroll/select.
- `?`: toggle help overlay.
- No per-entry prompts; corrupt entries are auto-skipped.

### 14.3 Completion

- On normal completion, show a summary overlay: archive counts by status, total entries, skipped/failed counts, source deletions and keeps, report path if any, and the first few problems with a count of the rest.
- The summary stays until the user presses `q`.
- On a fatal error, restore the terminal and print the error to stderr; exit 2.
- Install a panic hook that restores the terminal before the default panic output.

## 15. Headless output

- One start line per archive and one result line per archive, in completion order:

```
[ 1/57] photos.zip (zip) -> /data/photos/
[ 1/57] photos.zip: partial (117 ok, 3 skipped, 0 resumed)
```

- Skipped entries go to stderr:

```
  skip img/0007.jpg: crc (CRC32 mismatch)
```

- Final summary on stdout:

```
57 archives: 50 clean, 6 partial, 1 failed; 3 sources deleted; 2 kept (unverified)
```

- The report is the durable record; headless output is intentionally terse.
- `--no-tui` does not change exit codes or deletion behavior.

## 16. Report

`--report PATH` writes JSONL, one compact object per archive that started. The file is created/truncated at run start. Parent directories are created. A write failure is fatal.

Schema:

```json
{
  "archive": "/abs/path/photos.zip",
  "output": "/abs/path/photos",
  "format": "zip",
  "status": "partial",
  "verification_tier": "per-entry",
  "verification_complete": true,
  "entries_total": 120,
  "entries_ok": 117,
  "entries_resumed": 0,
  "entries_skipped": 3,
  "skipped": [
    {
      "path": "img/0007.jpg",
      "reason": "crc",
      "detail": "CRC32 mismatch"
    }
  ],
  "source_deleted": false,
  "delete_error": null,
  "error": null,
  "started_at": "2026-12-11T12:00:00Z",
  "duration_ms": 1234
}
```

Fields:

- `status`: `clean` | `partial` | `failed`.
- `verification_tier`: `per-entry` | `per-stream` | `header-only` | `none`.
- `verification_complete`: whether the tier's evidence actually verified.
- `entries_total` / `entries_ok` / `entries_resumed` / `entries_skipped`: counts of file/link entries; directories excluded. `entries_total = entries_ok + entries_skipped` (resumed is a subset of ok).
- `skipped[].reason`: `crc` | `encrypted` | `unsupported` | `unsafe-path` | `conflict` | `io` | `other`.
- `error`: archive-level error string, or null.
- `delete_error`: deletion failure string, or null.
- `started_at`: RFC3339 UTC; `duration_ms`: wall time.
- For a failed archive that never enumerated, counts are zero and `error` is set.
- A solid-block failure may under-report individual skipped paths; `entries_skipped` is authoritative.
- Interrupted runs omit archives that never started.

## 17. Error taxonomy

| Situation | Classification | Continue? |
|---|---|---|
| Bad entry CRC / decompression error | Skipped entry | yes (zip, 7z, rar best-effort) |
| Encrypted entry | Skipped entry (`encrypted`) | yes |
| Unsupported compression method | Skipped entry or failed archive | yes where possible |
| Unsafe path / escaping symlink | Skipped entry (`unsafe-path`) | yes |
| File/directory type conflict | Skipped entry (`conflict`) | yes |
| Header-encrypted archive | Failed archive | yes, next archive |
| Truncated / unreadable archive | Failed archive | yes, next archive |
| Extraction root cannot be created | Failed archive | yes, next archive |
| Single-stream checksum failure | Failed archive (no output file) | yes, next archive |
| tar header error / tar stream error | Partial or failed archive | yes, next archive |
| Disk full | Fatal | stop run, exit 2 |
| Report write failure | Fatal | stop run, exit 2 |
| Input folder missing / not a directory | Fatal | exit 2 |
| Worker panic | Failed archive | yes, next archive |

## 18. Testing strategy

### 18.1 Unit tests

- Suffix stripping and output naming, including compound suffixes, extensionless files, empty stems, and collisions.
- Candidate detection: extension allowlist, case-insensitivity, multipart ignore, magic override, extensionless magic, ignored `.docx`/`.jar`.
- Path sanitization: absolute paths, `..`, backslashes, drive prefixes, NUL, duplicate separators, symlink intermediates.
- Symlink target validation: in-root, out-of-root, absolute.
- Resume size matching and `--overwrite`.
- Report serialization and reason codes.
- Verification-tier completeness rules.
- CLI parsing, conflicts, and default jobs.

### 18.2 Integration tests

Generate fixtures in tests rather than checking in most binaries:

- Valid zip (stored and deflated), corrupt zip entry by flipping a payload byte, truncated zip, zip-slip entry, duplicate names, symlink in/out of root.
- Valid 7z (non-solid and solid), corrupt entry/block, encrypted header, entries without CRC where constructible.
- Valid tar, corrupt tar data (silent corruption), corrupt tar header (stop), tar symlink, hard link.
- Valid tar.gz/bz2/xz/zst, corrupt stream, truncated stream, xz check=none, zstd without content checksum.
- Single-stream gz/bz2/xz/zst valid and corrupt.
- RAR fixtures borrowed from the `unrar` crate's `data/` directory with attribution: solid, normal, encrypted, Unicode. A corrupted copy tests failure handling.
- Directory scan: nested folders, `--recursive`, ignored formats, multipart names, symlinked files.
- Output collisions: same basename with different formats.
- Deletion matrix: clean zip deleted; corrupt zip kept; plain tar kept; tar.gz clean deleted; tar.gz corrupt kept; checksum-less xz/zstd kept; single-stream clean deleted; delete failure simulated.
- Report contents and JSONL validity.
- Exit codes 0/1/2.
- Dry-run writes nothing and shows deletion eligibility.
- `--jobs 1` deterministic behavior; `--jobs 4` completes all archives.

### 18.3 TUI tests

- Render states with `ratatui::backend::TestBackend`: Setup at 70×18 and wider, preview, stopping banner, folder picker, running, paused, stopping, summary, help, too-small.
- Assert that status labels are textual, status colors reach the buffer, and the summary lists problems and the report path.
- Setup unit tests: focus order, jobs/report validation, stale-preview invalidation, zero-archive guard, pending start, picker selection, `NO_COLOR`, mouse click mapping.
- Key handling unit tests: setup Tab/Space/Enter/Esc/Ctrl+Q and run q/p/arrows/r/?.

### 18.4 Acceptance

- Run against a real folder of archives supplied by the user, including known-corrupt ones.
- Compare extracted output with system `unzip`/`7z`/`tar` for valid archives.
- Confirm no source is deleted unless clean and `--delete-source` is set.
- Confirm a second run resumes and does not rewrite files.
- Confirm the TUI remains responsive during a large run and that a stop leaves a resumable state.

## 19. Dependencies and build

| Crate | Version | Features | Purpose |
|---|---|---|---|
| `zip` | 9.9.0 | default | zip reader |
| `sevenz-rust2` | 0.27.0 | default | 7z reader |
| `tar` | 0.4.46 | default | tar reader |
| `flate2` | 1.1.11 | default | gzip |
| `bzip2` | 0.6.1 | default (`libbz2-rs-sys`) | bzip2 |
| `xz2` | 0.1.7 | `static` | xz via vendored liblzma |
| `zstd` | 0.14.5 | default | zstd |
| `unrar` | 0.5.8 | optional, default feature `rar` | rar |
| `ratatui` | 0.30.2 | default | TUI |
| `ratatui-interact` | 0.5.4 | `filesystem` | TUI inputs, folder picker, focus, mouse |
| `crossterm` | 0.29.0 | default | terminal events |
| `clap` | 4.6.10 | `derive` | CLI |
| `serde` | 1.0.230 | `derive` | report types |
| `serde_json` | 1.0.157 | default | JSONL |
| `crossbeam-channel` | 0.5.17 | default | worker/event channels |
| `tempfile` | 3.27.0 | default | temp files |
| `time` | 0.3.55 | `formatting`, `parsing` | RFC3339 |
| `thiserror` | 2.0.21 | default | domain errors |
| `anyhow` | 1.0.105 | default | binary error context |
| `ctrlc` | 3.5.4 | default | headless SIGINT |

Build requirements:

- Rust 1.93+ (`sevenz-rust2` MSRV); the development environment has 1.100.
- A C++14 compiler for the default `rar` feature. `g++` is available. Building without RAR is possible with `--no-default-features`.
- No system libarchive, liblzma, libbz2, or libzstd development packages are required. `xz2` is built with `static`; `bzip2` defaults to the pure-Rust `libbz2-rs-sys`; `zstd` builds its bundled C source.
- `std::fs::FileTimes`/`File::set_times` handles mtimes; a separate `filetime` dependency is not needed.
- The UnRAR freeware license text must ship with the binary/docs when the `rar` feature is enabled.

## 20. Future work

- Multipart RAR and split 7z.
- Exotic containers via libarchive or an external `7z`.
- Password prompting and decryption.
- `--delete-source=force` for unverified sources.
- Single-root unwrapping.
- Central `--out-dir`.
- Hard-link and sparse-file preservation.
- Optional per-entry size limits / zip-bomb guards.
- Windows first-class support.

## 21. Decision records

The five ADRs linked at the top are part of this specification. If implementation discovers a conflict with one, surface it rather than silently deviating.
