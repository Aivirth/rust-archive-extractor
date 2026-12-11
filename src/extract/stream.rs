use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::Arc;

use crate::extract::checksums;
use crate::extract::sink::{SinkError, SinkStats, SinkSummary};
use crate::extract::{RunControl, display_path, is_storage_full};
use crate::model::{Format, SkipReason, SkippedEntry};

/// Result of one single-stream extraction.
#[derive(Debug, Clone)]
pub struct StreamReport {
    pub summary: SinkSummary,
    pub verification_complete: bool,
    pub error: Option<String>,
    pub interrupted: bool,
}

/// Decompress one stream to a sibling output file.
pub fn extract(
    source: &Path,
    format: Format,
    output: &Path,
    overwrite: bool,
    control: &Arc<RunControl>,
) -> Result<StreamReport, SinkError> {
    if control.checkpoint() {
        return Ok(StreamReport {
            summary: SinkSummary::default(),
            verification_complete: false,
            error: None,
            interrupted: true,
        });
    }

    let has_check = checksums::has_stream_check(source, format);
    let entry_name = output
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| display_path(output));

    if !overwrite {
        match fs::symlink_metadata(output) {
            Ok(metadata) if metadata.is_dir() => {
                return Ok(StreamReport {
                    summary: SinkSummary::default(),
                    verification_complete: false,
                    error: Some(format!(
                        "output path exists and is a directory: {}",
                        output.display()
                    )),
                    interrupted: false,
                });
            }
            Ok(metadata) if metadata.is_file() => {
                return Ok(StreamReport {
                    summary: SinkSummary {
                        stats: SinkStats {
                            entries_ok: 1,
                            entries_resumed: 1,
                            entries_skipped: 0,
                        },
                        ..SinkSummary::default()
                    },
                    verification_complete: has_check,
                    error: None,
                    interrupted: false,
                });
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Ok(StreamReport {
                    summary: SinkSummary::default(),
                    verification_complete: false,
                    error: Some(format!("cannot inspect output path: {error}")),
                    interrupted: false,
                });
            }
        }
    }

    let parent = output.parent().unwrap_or_else(|| Path::new("."));
    let mut temp = match tempfile::Builder::new()
        .prefix(".archive-extractor-")
        .tempfile_in(parent)
    {
        Ok(temp) => temp,
        Err(error) => {
            if is_storage_full(&error) {
                return Err(SinkError::StorageFull);
            }
            return Ok(StreamReport {
                summary: SinkSummary::default(),
                verification_complete: false,
                error: Some(format!("cannot create output temp file: {error}")),
                interrupted: false,
            });
        }
    };

    let copy_result = (|| -> io::Result<()> {
        let file = File::open(source)?;
        let mut reader = decoder(file, format)?;
        io::copy(&mut reader, temp.as_file_mut())?;
        temp.as_file_mut().flush()?;
        Ok(())
    })();

    if let Err(error) = copy_result {
        if is_storage_full(&error) {
            return Err(SinkError::StorageFull);
        }
        return Ok(StreamReport {
            summary: SinkSummary {
                stats: SinkStats {
                    entries_ok: 0,
                    entries_resumed: 0,
                    entries_skipped: 1,
                },
                skipped: vec![SkippedEntry::new(
                    entry_name,
                    classify(&error),
                    format!("decompression failed: {error}"),
                )],
                warnings: Vec::new(),
                root_created: false,
            },
            verification_complete: false,
            error: Some(format!("decompression failed: {error}")),
            interrupted: false,
        });
    }

    if let Err(error) = apply_default_mode(temp.path()) {
        return Ok(StreamReport {
            summary: failed_summary(&entry_name, SkipReason::Io, error.to_string()),
            verification_complete: false,
            error: Some(format!("cannot set output permissions: {error}")),
            interrupted: false,
        });
    }

    match temp.persist(output) {
        Ok(_) => Ok(StreamReport {
            summary: SinkSummary {
                stats: SinkStats {
                    entries_ok: 1,
                    entries_resumed: 0,
                    entries_skipped: 0,
                },
                ..SinkSummary::default()
            },
            verification_complete: has_check,
            error: None,
            interrupted: false,
        }),
        Err(error) => {
            if is_storage_full(&error.error) {
                return Err(SinkError::StorageFull);
            }
            Ok(StreamReport {
                summary: failed_summary(&entry_name, SkipReason::Io, error.error.to_string()),
                verification_complete: false,
                error: Some(format!("cannot commit output file: {}", error.error)),
                interrupted: false,
            })
        }
    }
}

fn failed_summary(entry: &str, reason: SkipReason, detail: String) -> SinkSummary {
    SinkSummary {
        stats: SinkStats {
            entries_ok: 0,
            entries_resumed: 0,
            entries_skipped: 1,
        },
        skipped: vec![SkippedEntry::new(entry, reason, detail)],
        warnings: Vec::new(),
        root_created: false,
    }
}

fn decoder(file: File, format: Format) -> io::Result<Box<dyn Read>> {
    Ok(match format {
        Format::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
        Format::Bzip2 => Box::new(bzip2::read::BzDecoder::new(file)),
        Format::Xz => Box::new(xz2::read::XzDecoder::new(file)),
        Format::Zstd => Box::new(zstd::stream::read::Decoder::new(file)?),
        _ => unreachable!("not a single-stream format"),
    })
}

fn classify(error: &io::Error) -> SkipReason {
    match error.kind() {
        io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => SkipReason::Crc,
        _ => SkipReason::Io,
    }
}

#[cfg(unix)]
fn apply_default_mode(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
}

#[cfg(not(unix))]
fn apply_default_mode(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    fn compress(format: Format, data: &[u8]) -> Vec<u8> {
        match format {
            Format::Gzip => {
                use flate2::Compression;
                use flate2::write::GzEncoder;
                let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            }
            Format::Bzip2 => {
                use bzip2::Compression;
                use bzip2::write::BzEncoder;
                let mut encoder = BzEncoder::new(Vec::new(), Compression::best());
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            }
            Format::Xz => {
                let stream =
                    xz2::stream::Stream::new_easy_encoder(6, xz2::stream::Check::Crc64).unwrap();
                let mut encoder = xz2::write::XzEncoder::new_stream(Vec::new(), stream);
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            }
            Format::Zstd => {
                use zstd::stream::write::Encoder;
                let mut encoder = Encoder::new(Vec::new(), 3).unwrap();
                encoder.include_checksum(true).unwrap();
                encoder.write_all(data).unwrap();
                encoder.finish().unwrap()
            }
            _ => unreachable!(),
        }
    }

    fn scratch() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("notes.txt.gz");
        let output = dir.path().join("notes.txt");
        (dir, source, output)
    }

    fn run(
        source: &Path,
        output: &Path,
        format: Format,
        overwrite: bool,
    ) -> Result<StreamReport, SinkError> {
        extract(
            source,
            format,
            output,
            overwrite,
            &Arc::new(RunControl::new()),
        )
    }

    #[test]
    fn extracts_single_streams_and_strips_suffix() {
        for (format, suffix) in [
            (Format::Gzip, "gz"),
            (Format::Bzip2, "bz2"),
            (Format::Xz, "xz"),
            (Format::Zstd, "zst"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join(format!("notes.txt.{suffix}"));
            let output = dir.path().join("notes.txt");
            std::fs::write(&source, compress(format, b"hello stream")).unwrap();
            let report = run(&source, &output, format, false).unwrap();
            assert_eq!(std::fs::read(&output).unwrap(), b"hello stream");
            assert!(report.verification_complete);
            assert_eq!(report.summary.stats.entries_ok, 1);
        }
    }

    #[test]
    fn corrupt_stream_leaves_no_output_file() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("notes.txt.gz");
        let output = dir.path().join("notes.txt");
        let mut bytes = compress(Format::Gzip, b"hello stream");
        let position = bytes.len() - 10;
        bytes[position] ^= 0xff;
        std::fs::write(&source, bytes).unwrap();

        let report = run(&source, &output, Format::Gzip, false).unwrap();
        assert!(report.error.is_some());
        assert_eq!(report.summary.stats.entries_skipped, 1);
        assert!(!output.exists());
        assert!(!std::fs::read_dir(dir.path()).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".archive-extractor-")
        }));
    }

    #[test]
    fn truncated_stream_leaves_no_output_file() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("notes.txt.gz");
        let output = dir.path().join("notes.txt");
        let bytes = compress(Format::Gzip, b"hello stream");
        std::fs::write(&source, &bytes[..bytes.len() / 2]).unwrap();
        let report = run(&source, &output, Format::Gzip, false).unwrap();
        assert!(report.error.is_some());
        assert!(!output.exists());
    }

    #[test]
    fn resumes_matching_output_without_rewriting() {
        let (dir, source, output) = scratch();
        std::fs::write(&source, compress(Format::Gzip, b"from archive")).unwrap();
        std::fs::write(&output, b"prior contents").unwrap();
        let report = run(&source, &output, Format::Gzip, false).unwrap();
        assert_eq!(report.summary.stats.entries_resumed, 1);
        assert_eq!(std::fs::read(&output).unwrap(), b"prior contents");

        let report = run(&source, &output, Format::Gzip, true).unwrap();
        assert_eq!(report.summary.stats.entries_resumed, 0);
        assert_eq!(std::fs::read(&output).unwrap(), b"from archive");
        assert!(dir.path().exists());
    }

    #[test]
    fn directory_output_is_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("notes.txt.gz");
        let output = dir.path().join("notes.txt");
        std::fs::write(&source, compress(Format::Gzip, b"x")).unwrap();
        std::fs::create_dir(&output).unwrap();
        let report = run(&source, &output, Format::Gzip, false).unwrap();
        assert!(report.error.is_some());
        assert_eq!(report.summary.stats.entries_ok, 0);
    }

    #[test]
    fn xz_without_check_is_unverified() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("notes.txt.xz");
        let output = dir.path().join("notes.txt");
        let stream = xz2::stream::Stream::new_easy_encoder(6, xz2::stream::Check::None).unwrap();
        let mut encoder = xz2::write::XzEncoder::new_stream(Vec::new(), stream);
        encoder.write_all(b"hello").unwrap();
        let bytes = encoder.finish().unwrap();
        std::fs::write(&source, bytes).unwrap();

        let report = run(&source, &output, Format::Xz, false).unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), b"hello");
        assert!(!report.verification_complete);
        assert!(report.error.is_none());
    }
}
