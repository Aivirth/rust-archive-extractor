use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use unrar::Archive;

use crate::extract::BackendReport;
use crate::extract::sink::{EntrySink, FilePlan, SinkError};
use crate::model::{EntryKind, EntryMeta, SkipReason};

const MAX_SYMLINK_TARGET: u64 = 4096;

/// Extract a RAR archive through the embedded UnRAR library.
///
/// UnRAR provides no streaming reader, so file payloads are extracted to a
/// temp file beside the destination and committed through the shared sink.
pub fn extract(source: &Path, sink: &mut EntrySink) -> Result<BackendReport, SinkError> {
    let mut archive = match Archive::new(source).open_for_processing() {
        Ok(archive) => archive,
        Err(error) => {
            return Ok(BackendReport {
                verification_complete: false,
                error: Some(format!("cannot open rar archive: {error}")),
            });
        }
    };

    sink.ensure_root()?;

    let mut verification_complete = true;
    let mut archive_error: Option<String> = None;

    loop {
        let current = match archive.read_header() {
            Ok(Some(current)) => current,
            Ok(None) => break,
            Err(error) => {
                archive_error = Some(format!("rar header error: {error}"));
                verification_complete = false;
                break;
            }
        };

        let filename = current.entry().filename.clone();
        let is_directory = current.entry().is_directory();
        let is_encrypted = current.entry().is_encrypted();
        let is_split = current.entry().is_split();
        let size = current.entry().unpacked_size;
        let file_attr = current.entry().file_attr;
        let file_time = current.entry().file_time;

        let meta = EntryMeta {
            path: filename.clone(),
            kind: if is_directory {
                EntryKind::Directory
            } else if is_symlink(file_attr) {
                EntryKind::Symlink
            } else {
                EntryKind::File
            },
            size: Some(size),
            mode: unix_mode(file_attr),
            mtime: dos_time(file_time),
            // RAR always carries a per-file CRC; the library verifies it.
            has_checksum: true,
        };

        if is_split {
            sink.skip(
                &filename,
                SkipReason::Unsupported,
                "multipart rar entries are not supported",
            );
            match current.skip() {
                Ok(next) => archive = next,
                Err(error) => {
                    archive_error = Some(format!("rar entry error: {error}"));
                    verification_complete = false;
                    break;
                }
            }
            continue;
        }

        if is_encrypted {
            sink.skip(&filename, SkipReason::Encrypted, "entry is encrypted");
            match current.skip() {
                Ok(next) => archive = next,
                Err(error) => {
                    archive_error = Some(format!("rar entry error: {error}"));
                    verification_complete = false;
                    break;
                }
            }
            continue;
        }

        if is_directory {
            sink.add_dir(&meta)?;
            match current.skip() {
                Ok(next) => archive = next,
                Err(error) => {
                    archive_error = Some(format!("rar directory error: {error}"));
                    verification_complete = false;
                    break;
                }
            }
            continue;
        }

        if is_symlink(file_attr) {
            let temp = match temp_path_beside(sink.root()) {
                Ok(path) => path,
                Err(error) => {
                    if crate::extract::is_storage_full(&error) {
                        return Err(SinkError::StorageFull);
                    }
                    sink.skip(&filename, SkipReason::Io, error.to_string());
                    match current.skip() {
                        Ok(next) => archive = next,
                        Err(error) => {
                            archive_error = Some(format!("rar entry error: {error}"));
                            verification_complete = false;
                            break;
                        }
                    }
                    continue;
                }
            };

            match current.extract_to(&temp) {
                Ok(next) => {
                    archive = next;
                    match read_small_file(&temp) {
                        Ok(target) => {
                            sink.add_symlink(&meta, &target)?;
                        }
                        Err(error) => {
                            sink.skip(
                                &filename,
                                SkipReason::UnsafePath,
                                format!("cannot read symlink target: {error}"),
                            );
                        }
                    }
                    let _ = fs::remove_file(&temp);
                }
                Err(error) => {
                    let _ = fs::remove_file(&temp);
                    let reason = classify_error(&error);
                    sink.skip(&filename, reason, error.to_string());
                    archive_error = Some(format!("rar entry error: {error}"));
                    verification_complete = false;
                    break;
                }
            }
            continue;
        }

        let plan = sink.plan_file(&meta)?;
        let (final_path, relative) = match plan {
            FilePlan::Resumed | FilePlan::Skipped => {
                match current.skip() {
                    Ok(next) => archive = next,
                    Err(error) => {
                        archive_error = Some(format!("rar entry error: {error}"));
                        verification_complete = false;
                        break;
                    }
                }
                continue;
            }
            FilePlan::Write {
                final_path,
                relative,
            } => (final_path, relative),
        };

        let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
        let temp = match temp_path_beside(parent) {
            Ok(path) => path,
            Err(error) => {
                if crate::extract::is_storage_full(&error) {
                    return Err(SinkError::StorageFull);
                }
                sink.skip(&relative, SkipReason::Io, error.to_string());
                match current.skip() {
                    Ok(next) => archive = next,
                    Err(error) => {
                        archive_error = Some(format!("rar entry error: {error}"));
                        verification_complete = false;
                        break;
                    }
                }
                continue;
            }
        };

        match current.extract_to(&temp) {
            Ok(next) => {
                archive = next;
                sink.commit_external(&meta, &temp, &final_path, &relative)?;
            }
            Err(error) => {
                let _ = fs::remove_file(&temp);
                if error.code == unrar::error::Code::EWrite {
                    return Err(SinkError::StorageFull);
                }
                let reason = classify_error(&error);
                sink.skip(&relative, reason, error.to_string());
                archive_error = Some(format!("rar entry error: {error}"));
                verification_complete = false;
                break;
            }
        }
    }

    Ok(BackendReport {
        verification_complete: verification_complete && archive_error.is_none(),
        error: archive_error,
    })
}

/// Reserve a temp path that UnRAR can create; the placeholder is removed first.
fn temp_path_beside(parent: &Path) -> std::io::Result<PathBuf> {
    let temp = tempfile::Builder::new()
        .prefix(".archive-extractor-rar-")
        .tempfile_in(parent)?;
    let path = temp.path().to_path_buf();
    temp.close()?;
    Ok(path)
}

fn read_small_file(path: &Path) -> std::io::Result<PathBuf> {
    let mut file = File::open(path)?;
    let mut target = Vec::new();
    file.by_ref()
        .take(MAX_SYMLINK_TARGET + 1)
        .read_to_end(&mut target)?;
    if target.len() as u64 > MAX_SYMLINK_TARGET {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "symlink target exceeds 4096 bytes",
        ));
    }
    Ok(path_from_bytes(&target))
}

fn path_from_bytes(raw: &[u8]) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(std::ffi::OsStr::from_bytes(raw))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(raw).into_owned())
    }
}

#[cfg(unix)]
fn unix_mode(attributes: u32) -> Option<u32> {
    (attributes != 0).then_some(attributes & 0o7777)
}

#[cfg(not(unix))]
fn unix_mode(_attributes: u32) -> Option<u32> {
    None
}

#[cfg(unix)]
fn is_symlink(attributes: u32) -> bool {
    attributes & 0o170000 == 0o120000
}

#[cfg(not(unix))]
fn is_symlink(_attributes: u32) -> bool {
    false
}

fn dos_time(value: u32) -> Option<SystemTime> {
    let time = value & 0xffff;
    let date = value >> 16;
    let second = (time & 0x1f) * 2;
    let minute = (time >> 5) & 0x3f;
    let hour = (time >> 11) & 0x1f;
    let day = date & 0x1f;
    let month = (date >> 5) & 0x0f;
    let year = 1980 + ((date >> 9) & 0x7f);
    if second >= 60 || minute >= 60 || hour >= 24 || day == 0 || month == 0 {
        return None;
    }
    let month = time::Month::try_from(month as u8).ok()?;
    let date = time::Date::from_calendar_date(year as i32, month, day as u8).ok()?;
    let clock = time::Time::from_hms(hour as u8, minute as u8, second as u8).ok()?;
    let timestamp = time::PrimitiveDateTime::new(date, clock)
        .assume_utc()
        .unix_timestamp();
    let seconds = u64::try_from(timestamp).ok()?;
    Some(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
}

fn classify_error(error: &unrar::error::UnrarError) -> SkipReason {
    use unrar::error::Code;
    match error.code {
        Code::BadData => SkipReason::Crc,
        Code::MissingPassword | Code::BadPassword | Code::UnknownFormat => SkipReason::Encrypted,
        Code::ECreate | Code::EWrite | Code::ERead | Code::EOpen | Code::EClose => SkipReason::Io,
        _ => SkipReason::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{RunControl, SinkSummary};
    use std::sync::Arc;

    fn fixture(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/rar")
            .join(name)
    }

    fn run(source: &Path) -> (BackendReport, SinkSummary, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = EntrySink::new(root, false, Arc::new(RunControl::new()));
        let report = extract(source, &mut sink).unwrap();
        let summary = sink.finish();
        (report, summary, dir)
    }

    #[test]
    fn extracts_normal_and_solid_fixtures() {
        for name in ["version.rar", "solid.rar"] {
            let (report, summary, dir) = run(&fixture(name));
            assert!(report.error.is_none(), "{name}: {report:?}");
            assert!(summary.stats.entries_ok > 0, "{name}");
            assert_eq!(summary.stats.entries_skipped, 0, "{name}");
            assert!(report.verification_complete, "{name}");
            assert!(dir.path().join("out").is_dir());
        }
    }

    #[test]
    fn encrypted_fixture_does_not_prompt_and_fails_cleanly() {
        let (report, summary, _) = run(&fixture("crypted.rar"));
        assert_eq!(summary.stats.entries_ok, 0);
        assert!(report.error.is_some() || summary.stats.entries_skipped > 0);
    }

    #[test]
    fn corrupt_copy_is_reported_not_panicked() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("corrupt.rar");
        let mut bytes = fs::read(fixture("version.rar")).unwrap();
        let position = bytes.len() / 2;
        bytes[position] ^= 0xff;
        fs::write(&source, bytes).unwrap();

        let (report, _, _) = run(&source);
        assert!(report.error.is_some() || !report.verification_complete);
    }

    #[test]
    fn unicode_fixture_extracts() {
        let (report, summary, dir) = run(&fixture("unicode.rar"));
        assert!(report.error.is_none(), "{report:?}");
        assert!(summary.stats.entries_ok > 0);
        assert!(
            fs::read_dir(dir.path().join("out"))
                .unwrap()
                .next()
                .is_some()
        );
    }
}
