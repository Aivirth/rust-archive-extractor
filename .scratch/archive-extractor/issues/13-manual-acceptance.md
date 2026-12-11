# 13 — Manual acceptance on a real archive corpus

Status: ready-for-human
Depends on: 12

## Goal

Validate the finished tool against the archives that motivated it, not just generated fixtures. This ticket requires the user's real data and a human judgement call about output.

## Scope

- Run against a real input folder containing a mix of formats, including at least one known-corrupt archive.
- Confirm:
  - no corrupt entry or archive halts the run
  - the reported skipped entry/path matches the actual corruption
  - valid archives extract byte-identically to system `unzip`/`7z`/`tar` where applicable
  - no truncated final files remain
  - a second run resumes without rewriting matching files
  - `--overwrite` re-extracts
  - `--delete-source` deletes only clean, verified sources
  - plain tar sources are never deleted
  - checksum-less xz/zstd sources are never deleted
  - `--dry-run` writes nothing and its table matches what the real run does
  - the JSONL report is valid and contains the expected statuses
  - the TUI remains responsive, pause/stop work, and the summary is readable
  - a graceful stop leaves a resumable state
- Record the corpus shape and any surprises in the comments below this ticket. Do not attach sensitive archive contents.

## Acceptance criteria

- [ ] The user confirms the tool behaved correctly on the real corpus.
- [ ] At least one corrupt archive was skipped without halting the run.
- [ ] At least one clean archive had its source deleted intentionally, and at least one partial/unverified source was kept.
- [ ] Resume and `--overwrite` were both exercised.
- [ ] Any new edge case is filed as a follow-up ticket rather than silently worked around.

## Out of scope

- Fixing bugs found here; file them as new tickets against the spec.
- Performance benchmarking beyond “responsive on the real batch”.

## References

- Spec §2, §15, §16
