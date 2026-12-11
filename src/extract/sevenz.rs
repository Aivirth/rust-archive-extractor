use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use sevenz_rust2::{ArchiveEntry, ArchiveReader, EntryDecision, Password};

use crate::extract::BackendReport;
use crate::extract::sink::{BeginFile, CopyError, EntrySink, SinkError};
use crate::model::{EntryKind, EntryMeta, SkipReason};

const MAX_SYMLINK_TARGET: u64 = 4096;

/// Extract a 7z archive. A corrupt solid block is abandoned; later blocks run.
pub fn extract(source: &Path, sink: &mut EntrySink) -> Result<BackendReport, SinkError> {
    let file = match File::open(source) {
        Ok(file) => file,
        Err(error) => {
            return Ok(BackendReport {
                verification_complete: false,
                error: Some(format!("cannot open archive: {error}")),
            });
        }
    };
    let mut reader = match ArchiveReader::new(file, Password::empty()) {
        Ok(reader) => reader,
        Err(error) => {
            return Ok(BackendReport {
                verification_complete: false,
                error: Some(format!("cannot read 7z archive: {error}")),
            });
        }
    };

    sink.ensure_root()?;

    let total_entries = {
        let archive = reader.archive();
        archive
            .files
            .iter()
            .filter(|entry| !entry.is_directory && !entry.is_anti_item)
            .count() as u64
    };

    let mut fatal: Option<SinkError> = None;
    let mut interrupted = false;
    let mut abandoned_block = false;
    let mut verification_complete = true;
    let mut archive_error: Option<String> = None;

    let iteration = reader.for_each_entries_with_decision(|entry, input| {
        if entry.is_anti_item {
            return Ok(EntryDecision::Continue);
        }
        let path = PathBuf::from(&entry.name);
        let mode = unix_mode(entry);
        let kind = if entry.is_directory {
            EntryKind::Directory
        } else if mode.is_some_and(|mode| mode & 0o170000 == 0o120000) {
            EntryKind::Symlink
        } else {
            EntryKind::File
        };
        let mtime = if entry.has_last_modified_date {
            nt_time_to_system_time(entry.last_modified_date)
        } else {
            None
        };
        let meta = EntryMeta {
            path: path.clone(),
            kind,
            size: Some(entry.size),
            mode,
            mtime,
            has_checksum: entry.has_crc,
        };
        if !entry.is_directory && !entry.has_crc {
            verification_complete = false;
        }

        match kind {
            EntryKind::Directory => {
                if let Err(error) = sink.add_dir(&meta) {
                    return Ok(handle_sink_error(error, &mut fatal, &mut interrupted));
                }
                Ok(EntryDecision::Continue)
            }
            EntryKind::Symlink => match read_symlink_target(input) {
                Ok(target) => {
                    if let Err(error) = sink.add_symlink(&meta, &target) {
                        return Ok(handle_sink_error(error, &mut fatal, &mut interrupted));
                    }
                    Ok(EntryDecision::Continue)
                }
                Err(error) => {
                    let reason = classify_read_error(&error);
                    sink.skip(
                        &meta.path,
                        reason,
                        format!("cannot read symlink target: {error}"),
                    );
                    verification_complete = false;
                    abandoned_block = true;
                    Ok(EntryDecision::SkipBlock)
                }
            },
            EntryKind::File => {
                let begin = match sink.begin_file(&meta) {
                    Ok(begin) => begin,
                    Err(error) => {
                        return Ok(handle_sink_error(error, &mut fatal, &mut interrupted));
                    }
                };
                match begin {
                    BeginFile::Write => match sink.copy_from(input) {
                        Ok(_) => {
                            if let Err(error) = sink.commit(&meta) {
                                return Ok(handle_sink_error(error, &mut fatal, &mut interrupted));
                            }
                            Ok(EntryDecision::Continue)
                        }
                        Err(CopyError::StorageFull) => {
                            fatal = Some(SinkError::StorageFull);
                            Ok(EntryDecision::Stop)
                        }
                        Err(CopyError::Io(error)) => {
                            let reason = classify_read_error(&error);
                            sink.fail_current(reason, format!("cannot extract 7z entry: {error}"));
                            verification_complete = false;
                            abandoned_block = true;
                            Ok(EntryDecision::SkipBlock)
                        }
                    },
                    BeginFile::Resumed | BeginFile::Skipped => Ok(EntryDecision::Continue),
                }
            }
            EntryKind::Special => {
                sink.skip(&meta.path, SkipReason::Unsupported, "special entry");
                Ok(EntryDecision::Continue)
            }
        }
    });

    if let Err(error) = iteration
        && fatal.is_none()
        && !interrupted
    {
        archive_error = Some(format!("7z archive error: {error}"));
        verification_complete = false;
    }

    if let Some(error) = fatal {
        return Err(error);
    }
    if interrupted {
        return Err(SinkError::Interrupted);
    }

    if abandoned_block {
        let seen = sink.stats().entries_ok + sink.stats().entries_skipped;
        let unseen = total_entries.saturating_sub(seen);
        sink.add_unseen_skipped(
            unseen,
            "entries in an abandoned 7z block were not extracted",
        );
    }

    Ok(BackendReport {
        verification_complete,
        error: archive_error,
    })
}

fn unix_mode(entry: &ArchiveEntry) -> Option<u32> {
    if entry.has_windows_attributes && entry.windows_attributes & 0x8000 != 0 {
        Some(entry.windows_attributes >> 16)
    } else {
        None
    }
}

fn nt_time_to_system_time(value: sevenz_rust2::NtTime) -> Option<SystemTime> {
    const FILE_TIMES_PER_SEC: u64 = 10_000_000;
    const EPOCH_DIFF_SECS: u64 = 11_644_473_600;
    let ticks: u64 = value.into();
    let seconds = ticks / FILE_TIMES_PER_SEC;
    let nanos = u32::try_from((ticks % FILE_TIMES_PER_SEC) * 100).ok()?;
    if seconds >= EPOCH_DIFF_SECS {
        Some(SystemTime::UNIX_EPOCH + Duration::new(seconds - EPOCH_DIFF_SECS, nanos))
    } else {
        SystemTime::UNIX_EPOCH.checked_sub(Duration::new(EPOCH_DIFF_SECS - seconds, nanos))
    }
}

fn read_symlink_target(input: &mut dyn Read) -> io::Result<PathBuf> {
    let mut target = Vec::new();
    input
        .take(MAX_SYMLINK_TARGET + 1)
        .read_to_end(&mut target)?;
    if target.len() as u64 > MAX_SYMLINK_TARGET {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "symlink target exceeds 4096 bytes",
        ));
    }
    Ok(path_from_bytes(&target))
}

fn path_from_bytes(raw: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(OsStr::from_bytes(raw))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(raw).into_owned())
    }
}

fn classify_read_error(error: &io::Error) -> SkipReason {
    let message = error.to_string().to_ascii_lowercase();
    if message.contains("password") || message.contains("encrypt") {
        return SkipReason::Encrypted;
    }
    if message.contains("crc") || message.contains("checksum") {
        return SkipReason::Crc;
    }
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => SkipReason::Crc,
        _ => SkipReason::Io,
    }
}

fn handle_sink_error(
    error: SinkError,
    fatal: &mut Option<SinkError>,
    interrupted: &mut bool,
) -> EntryDecision {
    match error {
        SinkError::Interrupted => {
            *interrupted = true;
            EntryDecision::Stop
        }
        other => {
            *fatal = Some(other);
            EntryDecision::Stop
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{RunControl, SinkSummary};
    use sevenz_rust2::{ArchiveWriter, SourceReader};
    use std::io::Cursor;
    use std::sync::Arc;

    fn entry(name: &str, data: &[u8]) -> (ArchiveEntry, Cursor<Vec<u8>>) {
        (ArchiveEntry::new_file(name), Cursor::new(data.to_vec()))
    }

    fn non_solid(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
        for (name, data) in files {
            let (entry, reader) = entry(name, data);
            writer.push_archive_entry(entry, Some(reader)).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn solid(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = ArchiveWriter::new(Cursor::new(Vec::new())).unwrap();
        let mut entries = Vec::new();
        let mut readers = Vec::new();
        for (name, data) in files {
            let (entry, reader) = entry(name, data);
            entries.push(entry);
            readers.push(SourceReader::new(reader));
        }
        writer.push_archive_entries(entries, readers).unwrap();
        writer.finish().unwrap().into_inner()
    }

    fn run(bytes: &[u8]) -> (BackendReport, SinkSummary, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.7z");
        std::fs::write(&source, bytes).unwrap();
        let root = dir.path().join("out");
        let mut sink = EntrySink::new(root, false, Arc::new(RunControl::new()));
        let report = extract(&source, &mut sink).unwrap();
        let summary = sink.finish();
        (report, summary, dir)
    }

    #[test]
    fn extracts_non_solid_and_solid_archives() {
        for bytes in [
            non_solid(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta")]),
            solid(&[("a.txt", b"alpha"), ("sub/b.txt", b"beta")]),
        ] {
            let (report, summary, dir) = run(&bytes);
            assert_eq!(
                std::fs::read(dir.path().join("out/a.txt")).unwrap(),
                b"alpha"
            );
            assert_eq!(
                std::fs::read(dir.path().join("out/sub/b.txt")).unwrap(),
                b"beta"
            );
            assert_eq!(summary.stats.entries_ok, 2);
            assert_eq!(summary.stats.entries_skipped, 0);
            assert!(report.verification_complete);
            assert!(report.error.is_none());
        }
    }

    #[test]
    fn corrupt_non_solid_entry_is_skipped_and_later_entries_written() {
        let mut bytes = non_solid(&[("bad.txt", b"bad payload"), ("good.txt", b"good payload")]);
        let position = bytes
            .windows(b"bad payload".len())
            .position(|window| window == b"bad payload")
            .unwrap();
        bytes[position] ^= 0xff;
        let (_, summary, dir) = run(&bytes);
        assert_eq!(
            std::fs::read(dir.path().join("out/good.txt")).unwrap(),
            b"good payload"
        );
        assert_eq!(summary.stats.entries_ok, 1);
        assert!(summary.stats.entries_skipped >= 1);
    }

    #[test]
    fn truncated_header_fails_without_panicking() {
        let bytes = non_solid(&[("a.txt", b"alpha")]);
        let (report, summary, _) = run(&bytes[..bytes.len() / 2]);
        assert!(report.error.is_some());
        assert!(!report.verification_complete);
        assert_eq!(summary.stats.entries_ok, 0);
    }

    #[test]
    fn resume_through_shared_sink() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.7z");
        std::fs::write(&source, non_solid(&[("a.txt", b"alpha")])).unwrap();
        let root = dir.path().join("out");

        let mut sink = EntrySink::new(root.clone(), false, Arc::new(RunControl::new()));
        extract(&source, &mut sink).unwrap();
        sink.finish();

        let mut sink = EntrySink::new(root.clone(), false, Arc::new(RunControl::new()));
        extract(&source, &mut sink).unwrap();
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_resumed, 1);
    }
}
