# archive-extractor

Extract every archive in a folder, beside its source, without letting one
corrupt entry stop the batch.

Typical unzip tools abort the whole run when an entry fails and can leave a
truncated file behind. `archive-extractor` processes archives independently,
writes each file to a temp file and renames only after the data and size check
out, records corrupt entries, and keeps going. Re-running the same command
resumes: an existing file with the expected size is trusted and not rewritten
(see `--overwrite`). `--delete-source` removes only sources whose extraction is
clean and verified.

The default interface is a passive ratatui dashboard. `--no-tui` (or a
non-TTY environment) produces line-oriented output, and `--report` writes a
durable JSONL record.

## Build

Requirements:

- Rust 1.93 or newer (edition 2024).
- A C++14 compiler for the default `rar` feature.
- No system `libarchive`, `liblzma`, `libbz2`, or `libzstd` development
  packages: xz, bzip2, and zstd build their own sources.

```sh
cargo build --release
./target/release/archive-extractor --help
```

Build without RAR support (no C++ toolchain needed):

```sh
cargo build --release --no-default-features
```

With `--no-default-features`, RAR files are detected but reported as failed
with a "RAR support was not compiled in" error; every other format still works.

### Disk usage

Cargo never prunes stale artifacts from `target/`, so dependency updates,
feature switches, and toolchain upgrades keep adding to it. When the build
directory grows larger than expected:

```sh
cargo clean -n              # preview what would be deleted
cargo clean --profile dev   # debug artifacts only, keeps release builds
cargo clean                 # everything under target/
```

Downloaded crates live in `~/.cargo/registry`, shared by every Rust project.
Prune it with `cargo install cargo-cache && cargo cache --autoclean`, or remove
`~/.cargo/registry/src`; Cargo re-extracts it when needed.

## Usage

```text
archive-extractor [OPTIONS] [INPUT]

Arguments:
  [INPUT]  Folder to scan for archives (default: current folder)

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

Examples:

```sh
archive-extractor                         # scan the current folder
archive-extractor ~/Downloads/incoming
archive-extractor --recursive --jobs 8 --delete-source ~/archives
archive-extractor --no-tui --report failures.jsonl ~/archives
archive-extractor --dry-run ~/archives
archive-extractor --dry-run --delete-source ~/archives   # show would-delete column
```

Exit codes:

| Code | Meaning |
|---|---|
| `0` | Every archive clean, no archives found, or a successful dry run |
| `1` | At least one partial/failed archive, a failed source deletion, or an interruption |
| `2` | Fatal error: invalid input, report failure, disk full, terminal failure |

## Supported formats

| Format | Extensions | Output beside the source | Verification |
|---|---|---|---|
| zip | `.zip` | `<stem>/` | per-entry CRC |
| 7z | `.7z` | `<stem>/` | per-entry (or per-block) CRC |
| rar | `.rar` | `<stem>/` | per-entry CRC, best effort |
| tar | `.tar` | `<stem>/` | header-only |
| tar + gzip | `.tar.gz`, `.tgz` | `<stem>/` | gzip stream CRC |
| tar + bzip2 | `.tar.bz2`, `.tbz2`, `.tbz` | `<stem>/` | bzip2 stream CRC |
| tar + xz | `.tar.xz`, `.txz` | `<stem>/` | xz stream check when declared |
| tar + zstd | `.tar.zst`, `.tzst` | `<stem>/` | zstd content checksum when declared |
| gzip | `.gz` | `<stem>` | gzip stream CRC |
| bzip2 | `.bz2` | `<stem>` | bzip2 stream CRC |
| xz | `.xz` | `<stem>` | xz stream check when declared |
| zstd | `.zst` | `<stem>` | zstd content checksum when declared |

Compound suffixes are stripped from the longest match:
`photos.tar.gz` → `photos/`, not `photos.tar/`. An extensionless archive or a
name whose stem would be empty gets `.extracted`:
`backup` → `backup.extracted/`, `.zip` → `.zip.extracted/`.

If two candidates would write to the same sibling path (for example
`photos.zip` and `photos.7z`), each uses its full filename plus `.extracted`:
`photos.zip.extracted/` and `photos.7z.extracted/`. A disambiguated path that
would still hit another source or output is reported as a failed archive
rather than racing.

Detection is content-first. Zip, 7z, and RAR magic win over the filename; a
`foo.zip` that is really a 7z is extracted as 7z but still named `foo/`.
Gzip/bzip2/xz/zstd contents are probed for a tar header unless the compound
suffix already says tar. Files with non-archive extensions are ignored even if
their contents look like a zip, so `.docx`, `.jar`, and `.epub` are safe.
Multipart parts (`.z01`, `.r00`, `.7z.001`, `*.part1.rar`) are ignored.

## Extraction and safety

- Container archives extract into a sibling folder named after the archive.
  There is no single-root unwrapping: a zip containing `photos/a.jpg` produces
  `photos/photos/a.jpg`.
- Single-stream archives produce one sibling file.
- Every final file is written to a temp file in the destination directory,
  read to EOF, size-checked, metadata-applied, then renamed into place. A
  failed read, checksum, or write leaves no final file and no temp file.
- Absolute paths, drive/UNC prefixes, NUL bytes, and `..` components are
  rejected. Backslashes are treated as separators. Intermediate symlinks are
  never followed.
- Symlinks are created only when their targets are relative and stay inside
  the extraction root; otherwise the entry is skipped as `unsafe-path`.
- Hard links, devices, FIFOs, sockets, and symlinks on Windows are skipped as
  `unsupported`.
- File modes are `mode & 0o777` (setuid/setgid/sticky stripped), default
  `0o644`; directories default to `0o755` and archived directory modes/mtimes
  are applied deepest-first after extraction. Ownership is not preserved.
- Duplicate entry names: the later entry wins, with a warning.
- Source archives are never rewritten or repaired.
- If every output entry is skipped and the tool created an empty extraction
  root, that root is removed.

### Resume and overwrite

Without `--overwrite`, an existing regular file whose size equals the entry's
declared uncompressed size counts as a **resumed entry**: it is reported as OK
and is not rewritten. This trusts a same-size file even if its contents were
changed, so use `--overwrite` when you need a fresh verification. A size
mismatch re-extracts. `--overwrite` always re-extracts.

The same rule applies to single-stream output files.

## Source deletion

`--delete-source` is off by default. When enabled, a source is deleted
immediately after its archive reaches **clean**.

A source is kept when:

- the archive is partial or failed,
- the format is plain tar (header-only verification can never be clean),
- an xz/zstd stream declares no checksum,
- the deletion itself fails (recorded as `delete_error`; the archive stays
  clean, but the run exits `1`).

The tool never deletes anything but the source file.

## Verification tiers

| Tier | Formats | Clean extraction requires |
|---|---|---|
| per-entry | zip, 7z, rar | every written entry had a checksum that passed |
| per-stream | gzip, bzip2, tar.gz, tar.bz2 | the end-of-stream checksum passed |
| per-stream (if declared) | xz, zstd, tar.xz, tar.zst | the stream declared a check and it passed |
| header-only | tar | never complete; a fully extracted plain tar is **partial / UNVERIFIED** |

A plain tar therefore always shows `UNVERIFIED` and its source is never
deleted. Checksum-less xz/zstd archives are also kept.

## TUI

Run without `--no-tui` in a terminal of at least 70×18. If `INPUT` is omitted,
the current folder is scanned. The dashboard shows:

- a header with the input folder, archive counts, progress, workers, and state;
- an archive table (name, format, textual status, entries, skipped);
- a detail pane for the selected archive;
- an issues pane with recent skips and errors;
- a footer with key hints.

Statuses are textual: `PENDING`, `RUN`, `OK`, `UNVERIFIED`, `PARTIAL`, `FAILED`.

Keys:

| Key | Action |
|---|---|
| `q`, `Esc`, `Ctrl-C` | Graceful stop; on the summary, exit |
| `r` | Change the input folder and start a new run |
| `p` | Pause / resume |
| `↑`/`↓`, `j`/`k` | Select an archive |
| `PgUp`/`PgDn` | Jump ten archives |
| `Home`/`End` | First / last archive |
| `?` | Toggle help |

Press `r` at any time to change the input folder. Type a path (a leading `~`
is expanded) and press Enter; Esc cancels. If a run is in progress, it stops
first and lets in-flight entries finish, then the new run starts with the same
options. Changing the folder starts a new run, so `--report` is recreated for
that run.

Stopping lets in-flight entries finish, marks unfinished archives partial,
keeps their sources, and shows the summary. The summary stays until `q`. A
terminal smaller than 70×18 shows "Terminal too small" and keeps the run
going. If stdin/stdout is not a TTY or `TERM=dumb`, line output is used
automatically.

## Headless output

```text
[ 1/57] photos.zip (zip) -> /data/photos/
[ 1/57] photos.zip: partial (117 ok, 3 skipped, 0 resumed)
  skip img/0007.jpg: crc (CRC32 mismatch)
57 archives: 50 clean, 6 partial, 1 failed; 3 sources deleted; 2 kept
```

Start and result lines go to stdout; skips, warnings, and archive errors go to
stderr. The report, when requested, is the durable record.

## JSONL report

`--report PATH` creates/truncates the file at run start, creates parent
directories, and writes one compact JSON object per archive that started, in
completion order, flushing after each record. Paths are absolute. Timestamps
are RFC 3339 UTC.

```json
{"archive":"/data/photos.zip","output":"/data/photos","format":"zip","status":"partial","verification_tier":"per-entry","verification_complete":true,"entries_total":120,"entries_ok":117,"entries_resumed":0,"entries_skipped":3,"skipped":[{"path":"img/0007.jpg","reason":"crc","detail":"CRC32 mismatch"}],"source_deleted":false,"delete_error":null,"error":null,"started_at":"2026-12-11T12:00:00Z","duration_ms":1234}
```

- `status`: `clean`, `partial`, `failed`.
- `verification_tier`: `per-entry`, `per-stream`, `header-only`, `none`.
- `skipped[].reason`: `crc`, `encrypted`, `unsupported`, `unsafe-path`,
  `conflict`, `io`, `other`.
- Counts cover file and symlink entries; directories are excluded.
  `entries_total = entries_ok + entries_skipped`, and `entries_resumed` is a
  subset of `entries_ok`.
- Archives that never started are omitted.
- `--dry-run` and `--report` are mutually exclusive; a report write failure is
  fatal (exit `2`).

## Limitations

- No recursive extraction of archives found inside archives.
- No multipart archives.
- No exotic containers (cab, iso, arj, lzh, cpio, rpm, xar, wim, dmg).
- No password prompting or decryption. Encrypted entries are skipped;
  header-encrypted archives fail.
- No single-root unwrapping, central output directory, ownership/ACL/xattr,
  hard-link preservation, or sparse-file preservation.
- Plain tar data corruption cannot be detected; only the header is verified.
- RAR recovery is best effort, determined by what the UnRAR library can
  continue past. A bad entry may end that archive.

## Third-party notices

RAR support embeds the UnRAR C++ source through the `unrar` crate. Its license
and the attribution for the RAR test fixtures are in
[THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
