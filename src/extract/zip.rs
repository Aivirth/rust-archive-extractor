use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::extract::sink::{BeginFile, CopyError, EntrySink, SinkError};
use crate::extract::{BackendReport, is_storage_full};
use crate::model::{EntryKind, EntryMeta, SkipReason};

const MAX_SYMLINK_TARGET: u64 = 4096;

/// Extract a zip archive, dropping corrupt entries and continuing with the
/// next index.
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
    let mut archive = match ::zip::ZipArchive::new(file) {
        Ok(archive) => archive,
        Err(error) => {
            return Ok(BackendReport {
                verification_complete: false,
                error: Some(format!("cannot read zip archive: {error}")),
            });
        }
    };

    sink.ensure_root()?;

    if archive.has_duplicate_names() {
        sink.add_warning("zip contains duplicate names; later entries win");
    }

    let mut verification_complete = true;
    let mut archive_error = None;

    for index in 0..archive.len() {
        let data = match archive.by_index_data(index) {
            Ok(data) => data,
            Err(error) => {
                archive_error = Some(format!("cannot read entry {index}: {error}"));
                verification_complete = false;
                break;
            }
        };

        let path = entry_path(data.name_raw());
        let meta = EntryMeta {
            path: path.clone(),
            kind: if data.is_dir() {
                EntryKind::Directory
            } else if data.is_symlink() {
                EntryKind::Symlink
            } else {
                EntryKind::File
            },
            size: Some(data.size()),
            mode: data.unix_mode(),
            mtime: zip_time(data.last_modified()),
            has_checksum: true,
        };
        let encrypted = data.encrypted();
        drop(data);

        if encrypted {
            sink.skip(&path, SkipReason::Encrypted, "entry is encrypted");
            continue;
        }

        match meta.kind {
            EntryKind::Directory => {
                sink.add_dir(&meta)?;
            }
            EntryKind::Symlink => {
                let mut entry = match archive.by_index(index) {
                    Ok(entry) => entry,
                    Err(error) => {
                        if skip_by_index_error(sink, &path, &error) {
                            continue;
                        }
                        archive_error =
                            Some(format!("cannot open entry {}: {error}", path.display()));
                        verification_complete = false;
                        break;
                    }
                };

                let mut target = Vec::new();
                let mut limited = (&mut entry).take(MAX_SYMLINK_TARGET + 1);
                match limited.read_to_end(&mut target) {
                    Ok(_) => {}
                    Err(error) => {
                        sink.skip(
                            &path,
                            classify_read_error(&error),
                            format!("cannot read symlink target: {error}"),
                        );
                        continue;
                    }
                }
                if target.len() as u64 > MAX_SYMLINK_TARGET {
                    sink.skip(
                        &path,
                        SkipReason::UnsafePath,
                        "symlink target exceeds 4096 bytes",
                    );
                    continue;
                }
                let target_path = entry_path(&target);
                sink.add_symlink(&meta, &target_path)?;
            }
            EntryKind::File => {
                let mut entry = match archive.by_index(index) {
                    Ok(entry) => entry,
                    Err(error) => {
                        if skip_by_index_error(sink, &path, &error) {
                            continue;
                        }
                        archive_error =
                            Some(format!("cannot open entry {}: {error}", path.display()));
                        verification_complete = false;
                        break;
                    }
                };

                match sink.begin_file(&meta)? {
                    BeginFile::Write => match sink.copy_from(&mut entry) {
                        Ok(_) => sink.commit(&meta)?,
                        Err(CopyError::StorageFull) => return Err(SinkError::StorageFull),
                        Err(CopyError::Io(error)) => {
                            sink.fail_current(
                                classify_read_error(&error),
                                format!("cannot extract entry: {error}"),
                            );
                        }
                    },
                    BeginFile::Resumed | BeginFile::Skipped => {}
                }
            }
            EntryKind::Special => {}
        }
    }

    Ok(BackendReport {
        verification_complete: verification_complete && archive_error.is_none(),
        error: archive_error,
    })
}

/// Returns true when the error was handled as an entry-level skip.
fn skip_by_index_error(sink: &mut EntrySink, path: &Path, error: &::zip::result::ZipError) -> bool {
    match error {
        ::zip::result::ZipError::UnsupportedArchive(message)
            if *message == ::zip::result::ZipError::PASSWORD_REQUIRED =>
        {
            sink.skip(path, SkipReason::Encrypted, "entry is encrypted");
            true
        }
        ::zip::result::ZipError::InvalidPassword => {
            sink.skip(path, SkipReason::Encrypted, "entry is encrypted");
            true
        }
        ::zip::result::ZipError::CompressionMethodNotSupported(method) => {
            sink.skip(
                path,
                SkipReason::Unsupported,
                format!("unsupported compression method {method}"),
            );
            true
        }
        ::zip::result::ZipError::UnsupportedArchive(message) => {
            sink.skip(
                path,
                SkipReason::Unsupported,
                format!("unsupported entry: {message}"),
            );
            true
        }
        _ => false,
    }
}

fn classify_read_error(error: &io::Error) -> SkipReason {
    if is_storage_full(error) {
        return SkipReason::Io;
    }
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => SkipReason::Crc,
        io::ErrorKind::Unsupported => SkipReason::Unsupported,
        _ => SkipReason::Io,
    }
}

fn entry_path(raw: &[u8]) -> PathBuf {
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

fn zip_time(datetime: Option<::zip::DateTime>) -> Option<SystemTime> {
    let datetime = datetime?;
    let month = time::Month::try_from(datetime.month()).ok()?;
    let date =
        time::Date::from_calendar_date(datetime.year().into(), month, datetime.day()).ok()?;
    let clock = time::Time::from_hms(datetime.hour(), datetime.minute(), datetime.second()).ok()?;
    let timestamp = time::PrimitiveDateTime::new(date, clock)
        .assume_utc()
        .unix_timestamp();
    let seconds = u64::try_from(timestamp).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{RunControl, sink::EntrySink};
    use std::io::Write;
    use std::sync::Arc;
    use zip::CompressionMethod;
    use zip::write::{SimpleFileOptions, ZipWriter};

    fn make_zip(path: &Path, entries: &[(&str, &[u8])], stored: bool) {
        let file = File::create(path).unwrap();
        let mut writer = ZipWriter::new(file);
        let method = if stored {
            CompressionMethod::Stored
        } else {
            CompressionMethod::Deflated
        };
        let options = SimpleFileOptions::default()
            .compression_method(method)
            .unix_permissions(0o644);
        for (name, data) in entries {
            writer.start_file(*name, options).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }

    fn extract_zip(path: &Path, root: &Path, overwrite: bool) -> crate::extract::SinkSummary {
        let mut sink = EntrySink::new(root.to_path_buf(), overwrite, Arc::new(RunControl::new()));
        let report = extract(path, &mut sink).unwrap();
        if let Some(error) = &report.error {
            sink.add_warning(error.clone());
        }
        sink.finish()
    }

    #[test]
    fn extracts_stored_and_deflated_zips() {
        for stored in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("archive.zip");
            make_zip(
                &source,
                &[("top.txt", b"top"), ("nested/inner.txt", b"inner")],
                stored,
            );
            let root = dir.path().join("out");
            let summary = extract_zip(&source, &root, false);
            assert_eq!(summary.stats.entries_ok, 2);
            assert_eq!(summary.stats.entries_skipped, 0);
            assert_eq!(std::fs::read(root.join("top.txt")).unwrap(), b"top");
            assert_eq!(
                std::fs::read(root.join("nested/inner.txt")).unwrap(),
                b"inner"
            );
        }
    }

    #[test]
    fn corrupt_stored_entry_is_skipped_and_others_extracted() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        make_zip(
            &source,
            &[("good.txt", b"good data"), ("bad.txt", b"bad data")],
            true,
        );
        let mut bytes = std::fs::read(&source).unwrap();
        let position = bytes
            .windows(b"bad data".len())
            .position(|window| window == b"bad data")
            .unwrap();
        bytes[position] ^= 0xff;
        std::fs::write(&source, bytes).unwrap();

        let root = dir.path().join("out");
        let summary = extract_zip(&source, &root, false);
        assert_eq!(std::fs::read(root.join("good.txt")).unwrap(), b"good data");
        assert!(!root.join("bad.txt").exists());
        assert_eq!(summary.stats.entries_ok, 1);
        assert_eq!(summary.stats.entries_skipped, 1);
        assert_eq!(summary.skipped[0].path, "bad.txt");
        assert_eq!(summary.skipped[0].reason, SkipReason::Crc);
    }

    #[test]
    fn zip_slip_and_absolute_paths_are_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        make_zip(
            &source,
            &[
                ("../evil.txt", b"evil"),
                ("/abs.txt", b"abs"),
                ("ok.txt", b"ok"),
            ],
            true,
        );
        let root = dir.path().join("out");
        let summary = extract_zip(&source, &root, false);
        assert_eq!(std::fs::read(root.join("ok.txt")).unwrap(), b"ok");
        assert!(!dir.path().join("evil.txt").exists());
        assert!(!Path::new("/abs.txt").exists());
        assert_eq!(summary.stats.entries_ok, 1);
        assert_eq!(summary.stats.entries_skipped, 2);
        assert!(
            summary
                .skipped
                .iter()
                .all(|skipped| skipped.reason == SkipReason::UnsafePath)
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_created_only_in_root() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        {
            let file = File::create(&source).unwrap();
            let mut writer = ZipWriter::new(file);
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .unix_permissions(0o644);
            writer.start_file("target.txt", options).unwrap();
            writer.write_all(b"target").unwrap();
            writer
                .add_symlink("good-link", "target.txt", options)
                .unwrap();
            writer
                .add_symlink("bad-link", "../../etc/passwd", options)
                .unwrap();
            writer.finish().unwrap();
        }
        let root = dir.path().join("out");
        let summary = extract_zip(&source, &root, false);
        assert_eq!(
            std::fs::read_link(root.join("good-link")).unwrap(),
            PathBuf::from("target.txt")
        );
        assert!(!root.join("bad-link").exists());
        assert_eq!(summary.stats.entries_ok, 2);
        assert_eq!(summary.stats.entries_skipped, 1);
        assert_eq!(summary.skipped[0].reason, SkipReason::UnsafePath);
    }

    #[test]
    fn duplicate_names_later_wins_with_warning() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        make_zip(
            &source,
            &[("same1.txt", b"first"), ("same2.txt", b"second")],
            true,
        );
        // Patch the second name in both the local header and central directory.
        let mut bytes = std::fs::read(&source).unwrap();
        let positions: Vec<usize> = bytes
            .windows(b"same2.txt".len())
            .enumerate()
            .filter(|(_, window)| *window == b"same2.txt")
            .map(|(index, _)| index)
            .collect();
        assert!(positions.len() >= 2);
        for position in positions {
            bytes[position..position + b"same1.txt".len()].copy_from_slice(b"same1.txt");
        }
        std::fs::write(&source, bytes).unwrap();

        let root = dir.path().join("out");
        let summary = extract_zip(&source, &root, false);
        assert_eq!(std::fs::read(root.join("same1.txt")).unwrap(), b"second");
        assert!(
            summary
                .warnings
                .iter()
                .any(|warning| warning.contains("duplicate"))
        );
    }

    #[test]
    fn truncated_archive_fails_without_aborting() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        make_zip(&source, &[("a.txt", b"a")], true);
        let bytes = std::fs::read(&source).unwrap();
        std::fs::write(&source, &bytes[..bytes.len() / 2]).unwrap();

        let root = dir.path().join("out");
        let mut sink = EntrySink::new(root.clone(), false, Arc::new(RunControl::new()));
        let report = extract(&source, &mut sink).unwrap();
        assert!(report.error.is_some());
        assert!(!report.verification_complete);
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_ok, 0);
        assert!(!root.exists());
    }

    #[test]
    fn resume_and_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        make_zip(&source, &[("a.txt", b"original")], true);
        let root = dir.path().join("out");

        let first = extract_zip(&source, &root, false);
        assert_eq!(first.stats.entries_resumed, 0);

        let second = extract_zip(&source, &root, false);
        assert_eq!(second.stats.entries_resumed, 1);
        assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"original");

        std::fs::write(root.join("a.txt"), b"tampered").unwrap();
        let third = extract_zip(&source, &root, true);
        assert_eq!(third.stats.entries_resumed, 0);
        assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"original");
    }

    #[cfg(unix)]
    #[test]
    fn non_utf8_names_round_trip() {
        use std::os::unix::ffi::OsStrExt;

        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("archive.zip");
        let raw_name = b"bad\xffname.txt";
        {
            let file = File::create(&source).unwrap();
            let mut writer = ZipWriter::new(file);
            let options = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .unix_permissions(0o644)
                .name(raw_name);
            writer.start_file_with_options(options).unwrap();
            writer.write_all(b"raw").unwrap();
            writer.finish().unwrap();
        }

        let root = dir.path().join("out");
        let summary = extract_zip(&source, &root, false);
        assert_eq!(summary.stats.entries_ok, 1);
        let entry = std::fs::read_dir(&root).unwrap().next().unwrap().unwrap();
        assert_eq!(entry.file_name().as_bytes(), raw_name);
    }
}
