use std::ffi::OsStr;
use std::fs::File;
use std::io::{self, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::extract::BackendReport;
use crate::extract::checksums;
use crate::extract::sink::{BeginFile, CopyError, EntrySink, SinkError};
use crate::model::{EntryKind, EntryMeta, Format, SkipReason};

/// Extract a tar archive, optionally wrapped in a stream compressor.
pub fn extract(
    source: &Path,
    format: Format,
    sink: &mut EntrySink,
) -> Result<BackendReport, SinkError> {
    let file = match File::open(source) {
        Ok(file) => file,
        Err(error) => {
            return Ok(BackendReport {
                verification_complete: false,
                error: Some(format!("cannot open archive: {error}")),
            });
        }
    };
    let reader = match decoder(file, format) {
        Ok(reader) => reader,
        Err(error) => {
            return Ok(BackendReport {
                verification_complete: false,
                error: Some(format!("cannot initialize decompressor: {error}")),
            });
        }
    };

    sink.ensure_root()?;

    let stream_check = checksums::has_stream_check(source, format);
    let mut archive = tar::Archive::new(reader);
    let mut archive_error: Option<String> = None;

    {
        let mut entries = match archive.entries() {
            Ok(entries) => entries,
            Err(error) => {
                return Ok(BackendReport {
                    verification_complete: false,
                    error: Some(format!("cannot read tar entries: {error}")),
                });
            }
        };

        for next in &mut entries {
            let mut entry = match next {
                Ok(entry) => entry,
                Err(error) => {
                    archive_error = Some(format!("tar header error: {error}"));
                    break;
                }
            };

            let (meta, link_name, entry_type) = {
                let header = entry.header();
                let path = entry_path(header.path_bytes());
                let size = header.size().ok();
                let mode = header.mode().ok();
                let mtime = header.mtime().ok().and_then(|seconds| {
                    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
                });
                let link_name = header.link_name_bytes().map(|raw| entry_path(raw));
                let entry_type = header.entry_type();
                let kind = if entry_type.is_dir() {
                    EntryKind::Directory
                } else if entry_type.is_symlink() {
                    EntryKind::Symlink
                } else if entry_type.is_file() || entry_type.is_contiguous() {
                    EntryKind::File
                } else {
                    EntryKind::Special
                };
                (
                    EntryMeta {
                        path,
                        kind,
                        size,
                        mode,
                        mtime,
                        has_checksum: false,
                    },
                    link_name,
                    entry_type,
                )
            };

            if entry_type.is_hard_link() {
                sink.skip(
                    &meta.path,
                    SkipReason::Unsupported,
                    "hard links are not preserved",
                );
                continue;
            }
            if entry_type.is_dir() {
                sink.add_dir(&meta)?;
                continue;
            }
            if entry_type.is_symlink() {
                match link_name {
                    Some(target) => sink.add_symlink(&meta, &target)?,
                    None => sink.skip(
                        &meta.path,
                        SkipReason::UnsafePath,
                        "symlink entry has no target",
                    ),
                }
                continue;
            }
            if !(entry_type.is_file() || entry_type.is_contiguous()) {
                sink.skip(
                    &meta.path,
                    SkipReason::Unsupported,
                    "special tar entry (device, FIFO, or socket)",
                );
                continue;
            }

            match sink.begin_file(&meta)? {
                BeginFile::Write => match sink.copy_from(&mut entry) {
                    Ok(_) => sink.commit(&meta)?,
                    Err(CopyError::StorageFull) => return Err(SinkError::StorageFull),
                    Err(CopyError::Io(error)) => {
                        sink.fail_current(SkipReason::Io, format!("tar data error: {error}"));
                        archive_error = Some(format!("tar data error: {error}"));
                        break;
                    }
                },
                BeginFile::Resumed | BeginFile::Skipped => {}
            }
        }
    }

    let drain_error = drain(archive.into_inner());

    let verification_complete = match format {
        Format::Tar => false,
        Format::TarGz | Format::TarBz2 => archive_error.is_none() && drain_error.is_none(),
        Format::TarXz | Format::TarZst => {
            stream_check && archive_error.is_none() && drain_error.is_none()
        }
        _ => false,
    };
    let error =
        archive_error.or_else(|| drain_error.map(|error| format!("tar stream error: {error}")));

    Ok(BackendReport {
        verification_complete,
        error,
    })
}

fn decoder(file: File, format: Format) -> io::Result<Box<dyn Read>> {
    let buffered = BufReader::new(file);
    Ok(match format {
        Format::Tar => Box::new(buffered),
        Format::TarGz => Box::new(flate2::read::GzDecoder::new(buffered)),
        Format::TarBz2 => Box::new(bzip2::read::BzDecoder::new(buffered)),
        Format::TarXz => Box::new(xz2::read::XzDecoder::new(buffered)),
        Format::TarZst => Box::new(zstd::stream::read::Decoder::new(buffered)?),
        _ => unreachable!("not a tar format"),
    })
}

fn drain(mut reader: Box<dyn Read>) -> Option<io::Error> {
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) => return None,
            Ok(_) => {}
            Err(error) => return Some(error),
        }
    }
}

fn entry_path(raw: std::borrow::Cow<'_, [u8]>) -> PathBuf {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        PathBuf::from(OsStr::from_bytes(&raw))
    }
    #[cfg(not(unix))]
    {
        PathBuf::from(String::from_utf8_lossy(&raw).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::{RunControl, sink::EntrySink};
    use std::io::Write;
    use std::sync::Arc;
    use tar::{Builder, EntryType, Header};

    fn tar_bytes() -> Vec<u8> {
        let mut builder = Builder::new(Vec::new());

        let mut file = Header::new_gnu();
        file.set_size(5);
        file.set_mode(0o644);
        file.set_mtime(1_600_000_000);
        file.set_entry_type(EntryType::Regular);
        file.set_cksum();
        builder
            .append_data(&mut file, "a.txt", &b"hello"[..])
            .unwrap();

        let mut dir = Header::new_gnu();
        dir.set_size(0);
        dir.set_mode(0o755);
        dir.set_entry_type(EntryType::Directory);
        dir.set_cksum();
        builder.append_data(&mut dir, "sub/", &[][..]).unwrap();

        let mut nested = Header::new_gnu();
        nested.set_size(3);
        nested.set_mode(0o600);
        nested.set_entry_type(EntryType::Regular);
        nested.set_cksum();
        builder
            .append_data(&mut nested, "sub/b.txt", &b"bcd"[..])
            .unwrap();

        let mut link = Header::new_gnu();
        link.set_size(0);
        link.set_mode(0o777);
        link.set_entry_type(EntryType::Symlink);
        link.set_link_name("a.txt").unwrap();
        link.set_cksum();
        builder.append_data(&mut link, "link.txt", &[][..]).unwrap();

        let mut hard = Header::new_gnu();
        hard.set_size(0);
        hard.set_mode(0o644);
        hard.set_entry_type(EntryType::Link);
        hard.set_link_name("a.txt").unwrap();
        hard.set_cksum();
        builder.append_data(&mut hard, "hard.txt", &[][..]).unwrap();

        builder.into_inner().unwrap()
    }

    fn gzip(data: &[u8]) -> Vec<u8> {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn bzip(data: &[u8]) -> Vec<u8> {
        use bzip2::Compression;
        use bzip2::write::BzEncoder;
        let mut encoder = BzEncoder::new(Vec::new(), Compression::best());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn xz(data: &[u8], check: xz2::stream::Check) -> Vec<u8> {
        let stream = xz2::stream::Stream::new_easy_encoder(6, check).unwrap();
        let mut encoder = xz2::write::XzEncoder::new_stream(Vec::new(), stream);
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn zstd(data: &[u8], checksum: bool) -> Vec<u8> {
        use zstd::stream::write::Encoder;
        let mut encoder = Encoder::new(Vec::new(), 3).unwrap();
        encoder.include_checksum(checksum).unwrap();
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    fn run(
        bytes: &[u8],
        format: Format,
        name: &str,
    ) -> (BackendReport, crate::extract::SinkSummary, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join(name);
        std::fs::write(&source, bytes).unwrap();
        let root = dir.path().join("out");
        let mut sink = EntrySink::new(root.clone(), false, Arc::new(RunControl::new()));
        let report = extract(&source, format, &mut sink).unwrap();
        let summary = sink.finish();
        // Keep the tempdir alive by leaking it; these tests only inspect the result.
        std::mem::forget(dir);
        (report, summary, root)
    }

    #[test]
    fn extracts_plain_tar_and_marks_verification_incomplete() {
        let (report, summary, root) = run(&tar_bytes(), Format::Tar, "a.tar");
        assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"hello");
        assert_eq!(std::fs::read(root.join("sub/b.txt")).unwrap(), b"bcd");
        #[cfg(unix)]
        assert_eq!(
            std::fs::read_link(root.join("link.txt")).unwrap(),
            PathBuf::from("a.txt")
        );
        assert!(!root.join("hard.txt").exists());
        assert!(!report.verification_complete);
        assert_eq!(summary.stats.entries_ok, 3);
        assert_eq!(summary.skipped[0].reason, SkipReason::Unsupported);
    }

    #[test]
    fn extracts_every_compressed_tar_variant() {
        let raw = tar_bytes();
        let cases = [
            ("a.tar.gz", gzip(&raw), Format::TarGz),
            ("a.tar.bz2", bzip(&raw), Format::TarBz2),
            (
                "a.tar.xz",
                xz(&raw, xz2::stream::Check::Crc64),
                Format::TarXz,
            ),
            ("a.tar.zst", zstd(&raw, true), Format::TarZst),
        ];
        for (name, bytes, format) in cases {
            let (report, summary, root) = run(&bytes, format, name);
            assert_eq!(
                std::fs::read(root.join("a.txt")).unwrap(),
                b"hello",
                "{name}"
            );
            assert!(report.verification_complete, "{name}: {report:?}");
            assert_eq!(summary.stats.entries_skipped, 1, "{name}");
        }
    }

    #[test]
    fn checksum_less_xz_and_zstd_are_incomplete() {
        let raw = tar_bytes();
        let (report, _, root) = run(
            &xz(&raw, xz2::stream::Check::None),
            Format::TarXz,
            "a.tar.xz",
        );
        assert!(!report.verification_complete);
        assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"hello");

        let (report, _, _) = run(&zstd(&raw, false), Format::TarZst, "a.tar.zst");
        assert!(!report.verification_complete);
    }

    #[test]
    fn corrupt_tar_header_stops_the_archive() {
        let mut bytes = tar_bytes();
        bytes[0] ^= 0xff;
        let (report, summary, _) = run(&bytes, Format::Tar, "a.tar");
        assert!(report.error.is_some());
        assert!(!report.verification_complete);
        assert_eq!(summary.stats.entries_ok, 0);
    }

    #[test]
    fn corrupt_gzip_stream_reports_error_after_earlier_output() {
        let mut bytes = gzip(&tar_bytes());
        let position = bytes.len() - 12;
        bytes[position] ^= 0xff;
        let (report, summary, root) = run(&bytes, Format::TarGz, "a.tar.gz");
        assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"hello");
        assert!(report.error.is_some());
        assert!(!report.verification_complete);
        assert!(summary.stats.entries_ok >= 1);
    }

    #[test]
    fn corrupt_tar_payload_is_silently_wrong_for_plain_tar() {
        let mut bytes = tar_bytes();
        let position = bytes
            .windows(5)
            .position(|window| window == b"hello")
            .unwrap();
        bytes[position] = b'j';
        let (report, summary, root) = run(&bytes, Format::Tar, "a.tar");
        assert!(report.error.is_none());
        assert_eq!(std::fs::read(root.join("a.txt")).unwrap(), b"jello");
        assert!(!report.verification_complete);
        assert!(summary.stats.entries_ok >= 1);
    }

    #[test]
    fn corrupt_tar_gz_payload_is_caught_by_stream_checksum() {
        let mut bytes = gzip(&tar_bytes());
        let position = bytes.len() / 2;
        bytes[position] ^= 0xff;
        let (report, _, _) = run(&bytes, Format::TarGz, "a.tar.gz");
        assert!(report.error.is_some());
        assert!(!report.verification_complete);
    }
}
