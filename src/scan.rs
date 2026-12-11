use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use crate::model::{Candidate, Format, OutputKind};
use crate::naming;

/// Non-fatal problem encountered while scanning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanWarning {
    pub path: PathBuf,
    pub message: String,
}

/// Result of scanning the input folder.
#[derive(Debug, Default)]
pub struct ScanOutcome {
    pub candidates: Vec<Candidate>,
    pub warnings: Vec<ScanWarning>,
}

/// Walk the input folder and produce a deterministic candidate list.
pub fn scan(input: &Path, recursive: bool) -> ScanOutcome {
    let mut outcome = ScanOutcome::default();
    let mut files = Vec::new();

    let mut stack = vec![input.to_path_buf()];
    while let Some(directory) = stack.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                outcome.warnings.push(ScanWarning {
                    path: directory,
                    message: format!("cannot read directory: {error}"),
                });
                continue;
            }
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    outcome.warnings.push(ScanWarning {
                        path: directory.clone(),
                        message: format!("cannot read directory entry: {error}"),
                    });
                    continue;
                }
            };
            let file_type = match entry.file_type() {
                Ok(file_type) => file_type,
                Err(error) => {
                    outcome.warnings.push(ScanWarning {
                        path: entry.path(),
                        message: format!("cannot inspect entry: {error}"),
                    });
                    continue;
                }
            };
            if file_type.is_symlink() {
                continue;
            }
            if file_type.is_dir() {
                if recursive {
                    stack.push(entry.path());
                }
                continue;
            }
            if file_type.is_file() {
                files.push(entry.path());
            }
        }
    }

    files.sort();
    for path in files {
        match detect_candidate(&path) {
            Ok(Some(candidate)) => outcome.candidates.push(candidate),
            Ok(None) => {}
            Err(message) => {
                outcome.warnings.push(ScanWarning {
                    path: path.clone(),
                    message: message.clone(),
                });
                if let Some(candidate) = unreadable_candidate(&path, message) {
                    outcome.candidates.push(candidate);
                }
            }
        }
    }

    outcome
        .candidates
        .sort_by(|left, right| left.source.cmp(&right.source));
    naming::resolve_collisions(&mut outcome.candidates);
    outcome
}

/// Decide whether one file is a candidate and what its output plan is.
fn detect_candidate(path: &Path) -> Result<Option<Candidate>, String> {
    let name = match path.file_name() {
        Some(name) => name,
        None => return Ok(None),
    };
    if is_multipart(name) {
        return Ok(None);
    }

    let suffix = naming::matched_suffix(name);
    let has_unknown_extension = suffix.is_none() && has_extension(name);
    if has_unknown_extension {
        // Non-archive extensions are ignored even when the contents are an archive.
        return Ok(None);
    }

    let prefix = read_prefix(path).map_err(|error| format!("cannot read file: {error}"))?;
    let magic = sniff_magic(&prefix);

    let format = match magic {
        Some(Format::Zip) | Some(Format::SevenZ) | Some(Format::Rar) => magic,
        Some(Format::Gzip) | Some(Format::Bzip2) | Some(Format::Xz) | Some(Format::Zstd) => {
            let stream_format = magic.expect("stream magic");
            if let Some(suffix) = suffix {
                if let Some(tar_format) = tar_variant_for_suffix(suffix) {
                    Some(tar_format)
                } else if inner_is_tar(path, stream_format) {
                    Some(tar_variant(stream_format))
                } else {
                    Some(stream_format)
                }
            } else if inner_is_tar(path, stream_format) {
                Some(tar_variant(stream_format))
            } else {
                Some(stream_format)
            }
        }
        Some(Format::Tar) => Some(Format::Tar),
        _ => suffix.and_then(format_for_suffix),
    };

    let Some(format) = format else {
        return Ok(None);
    };

    let output_kind = if format.is_container() {
        OutputKind::Container
    } else {
        OutputKind::SingleFile
    };
    let output = match output_kind {
        OutputKind::Container => naming::container_output(path),
        OutputKind::SingleFile => naming::single_output(path),
    };

    Ok(Some(Candidate {
        source: path.to_path_buf(),
        format,
        output,
        output_kind,
        plan_error: None,
    }))
}

fn read_prefix(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut file = File::open(path)?;
    let mut buffer = vec![0u8; 512];
    let mut filled = 0;
    while filled < buffer.len() {
        match file.read(&mut buffer[filled..])? {
            0 => break,
            read => filled += read,
        }
    }
    buffer.truncate(filled);
    Ok(buffer)
}

/// When a known archive suffix is present but the file cannot be read, keep it
/// as a candidate so the run and dry-run can report a failed archive instead of
/// silently dropping it.
fn unreadable_candidate(path: &Path, message: String) -> Option<Candidate> {
    let name = path.file_name()?;
    if is_multipart(name) {
        return None;
    }
    let suffix = naming::matched_suffix(name)?;
    let format = format_for_suffix(suffix)?;
    let output_kind = if format.is_container() {
        OutputKind::Container
    } else {
        OutputKind::SingleFile
    };
    let output = match output_kind {
        OutputKind::Container => naming::container_output(path),
        OutputKind::SingleFile => naming::single_output(path),
    };
    Some(Candidate {
        source: path.to_path_buf(),
        format,
        output,
        output_kind,
        plan_error: Some(format!("cannot read archive: {message}")),
    })
}

/// Identify a format by leading bytes and, for tar, the header at offset 257.
pub fn sniff_magic(prefix: &[u8]) -> Option<Format> {
    if prefix.starts_with(b"PK\x03\x04")
        || prefix.starts_with(b"PK\x05\x06")
        || prefix.starts_with(b"PK\x07\x08")
    {
        return Some(Format::Zip);
    }
    if prefix.starts_with(b"7z\xbc\xaf\x27\x1c") {
        return Some(Format::SevenZ);
    }
    if prefix.starts_with(b"Rar!\x1a\x07\x00") || prefix.starts_with(b"Rar!\x1a\x07\x01\x00") {
        return Some(Format::Rar);
    }
    if prefix.starts_with(b"\x1f\x8b") {
        return Some(Format::Gzip);
    }
    if prefix.starts_with(b"BZh") {
        return Some(Format::Bzip2);
    }
    if prefix.starts_with(b"\xfd7zXZ\x00") {
        return Some(Format::Xz);
    }
    if prefix.starts_with(b"\x28\xb5\x2f\xfd") {
        return Some(Format::Zstd);
    }
    if prefix.len() >= 262 && &prefix[257..262] == b"ustar" {
        return Some(Format::Tar);
    }
    None
}

/// Map a stream format to its tar-wrapped variant.
pub fn tar_variant(format: Format) -> Format {
    match format {
        Format::Gzip => Format::TarGz,
        Format::Bzip2 => Format::TarBz2,
        Format::Xz => Format::TarXz,
        Format::Zstd => Format::TarZst,
        other => other,
    }
}

fn tar_variant_for_suffix(suffix: &str) -> Option<Format> {
    match suffix {
        ".tar.gz" | ".tgz" => Some(Format::TarGz),
        ".tar.bz2" | ".tbz2" | ".tbz" => Some(Format::TarBz2),
        ".tar.xz" | ".txz" => Some(Format::TarXz),
        ".tar.zst" | ".tzst" => Some(Format::TarZst),
        _ => None,
    }
}

pub fn format_for_suffix(suffix: &str) -> Option<Format> {
    match suffix {
        ".zip" => Some(Format::Zip),
        ".7z" => Some(Format::SevenZ),
        ".rar" => Some(Format::Rar),
        ".tar" => Some(Format::Tar),
        ".tar.gz" | ".tgz" => Some(Format::TarGz),
        ".tar.bz2" | ".tbz2" | ".tbz" => Some(Format::TarBz2),
        ".tar.xz" | ".txz" => Some(Format::TarXz),
        ".tar.zst" | ".tzst" => Some(Format::TarZst),
        ".gz" => Some(Format::Gzip),
        ".bz2" => Some(Format::Bzip2),
        ".xz" => Some(Format::Xz),
        ".zst" => Some(Format::Zstd),
        _ => None,
    }
}

/// Decompress a small prefix of a stream and check for a tar header.
fn inner_is_tar(path: &Path, format: Format) -> bool {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(_) => return false,
    };
    let mut reader: Box<dyn Read> = match format {
        Format::Gzip => Box::new(flate2::read::GzDecoder::new(file)),
        Format::Bzip2 => Box::new(bzip2::read::BzDecoder::new(file)),
        Format::Xz => Box::new(xz2::read::XzDecoder::new(file)),
        Format::Zstd => match zstd::stream::read::Decoder::new(file) {
            Ok(decoder) => Box::new(decoder),
            Err(_) => return false,
        },
        _ => return false,
    };

    let mut buffer = [0u8; 512];
    let mut filled = 0;
    while filled < buffer.len() {
        match reader.read(&mut buffer[filled..]) {
            Ok(0) => break,
            Ok(read) => filled += read,
            Err(_) => return false,
        }
    }
    filled >= 262 && &buffer[257..262] == b"ustar"
}

fn has_extension(name: &std::ffi::OsStr) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|extension| !extension.is_empty())
}

/// Multipart parts and split archives are out of scope and ignored.
fn is_multipart(name: &std::ffi::OsStr) -> bool {
    let lower = name.to_string_lossy().to_ascii_lowercase();
    let extension = lower.rsplit_once('.').map(|(_, extension)| extension);

    if let Some(extension) = extension {
        if extension.len() == 3 {
            let bytes = extension.as_bytes();
            if (bytes[0] == b'z' || bytes[0] == b'r') && bytes[1..].iter().all(u8::is_ascii_digit) {
                return true;
            }
        }
        if extension.len() >= 3 && extension.bytes().all(|byte| byte.is_ascii_digit()) {
            return true;
        }
    }

    if let Some(stem) = lower.strip_suffix(".rar")
        && let Some((_, part)) = stem.rsplit_once(".part")
        && !part.is_empty()
        && part.bytes().all(|byte| byte.is_ascii_digit())
    {
        return true;
    }

    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn write(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn fake_tar(extra: &[u8]) -> Vec<u8> {
        let mut header = vec![0u8; 512];
        header[257..262].copy_from_slice(b"ustar");
        header.extend_from_slice(extra);
        header
    }

    fn gzip_bytes(data: &[u8]) -> Vec<u8> {
        use flate2::Compression;
        use flate2::write::GzEncoder;
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }

    #[test]
    fn empty_folder_has_no_candidates() {
        let dir = tempfile::tempdir().unwrap();
        let outcome = scan(dir.path(), false);
        assert!(outcome.candidates.is_empty());
        assert!(outcome.warnings.is_empty());
    }

    #[test]
    fn detects_known_extensions_and_ignores_documents() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("photos.zip"), b"PK\x03\x04rest");
        write(&dir.path().join("docs.7z"), b"7z\xbc\xaf\x27\x1crest");
        write(&dir.path().join("image.docx"), b"PK\x03\x04rest");
        write(&dir.path().join("library.jar"), b"PK\x03\x04rest");
        write(&dir.path().join("book.epub"), b"PK\x03\x04rest");
        write(&dir.path().join("notes.txt"), b"hello");

        let outcome = scan(dir.path(), false);
        let names: Vec<_> = outcome
            .candidates
            .iter()
            .map(|candidate| {
                candidate
                    .source
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["docs.7z", "photos.zip"]);
        assert_eq!(outcome.candidates[0].format, Format::SevenZ);
        assert_eq!(outcome.candidates[1].format, Format::Zip);
    }

    #[test]
    fn magic_overrides_container_extension() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("photos.zip"), b"7z\xbc\xaf\x27\x1crest");
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates[0].format, Format::SevenZ);
        assert_eq!(outcome.candidates[0].output, dir.path().join("photos"));
    }

    #[test]
    fn extensionless_archive_is_detected_and_named() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("blob"), b"PK\x03\x04rest");
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates.len(), 1);
        assert_eq!(outcome.candidates[0].format, Format::Zip);
        assert_eq!(
            outcome.candidates[0].output,
            dir.path().join("blob.extracted")
        );
    }

    #[test]
    fn extensionless_non_archive_is_ignored() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("blob"), b"not an archive");
        assert!(scan(dir.path(), false).candidates.is_empty());
    }

    #[test]
    fn extension_fallback_when_magic_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("broken.zip"), b"garbage");
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates.len(), 1);
        assert_eq!(outcome.candidates[0].format, Format::Zip);
    }

    #[test]
    fn compound_suffix_selects_tar_variant() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("archive.tar.gz"),
            &gzip_bytes(&fake_tar(b"data")),
        );
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates[0].format, Format::TarGz);
        assert_eq!(outcome.candidates[0].output, dir.path().join("archive"));
    }

    #[test]
    fn gzip_suffix_with_tar_payload_detects_tar() {
        let dir = tempfile::tempdir().unwrap();
        write(
            &dir.path().join("archive.gz"),
            &gzip_bytes(&fake_tar(b"data")),
        );
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates[0].format, Format::TarGz);
    }

    #[test]
    fn gzip_suffix_without_tar_payload_is_single_stream() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("notes.txt.gz"), &gzip_bytes(b"plain text"));
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates[0].format, Format::Gzip);
        assert_eq!(outcome.candidates[0].output, dir.path().join("notes.txt"));
    }

    #[test]
    fn miscased_suffix_is_accepted() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("PHOTOS.ZIP"), b"PK\x03\x04rest");
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates.len(), 1);
        assert_eq!(outcome.candidates[0].format, Format::Zip);
        assert_eq!(outcome.candidates[0].output, dir.path().join("PHOTOS"));
    }

    #[test]
    fn multipart_names_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("split.z01"), b"PK\x03\x04rest");
        write(&dir.path().join("split.r00"), b"Rar!\x1a\x07\x00rest");
        write(&dir.path().join("split.7z.001"), b"7z\xbc\xaf\x27\x1crest");
        write(&dir.path().join("split.part1.rar"), b"Rar!\x1a\x07\x00rest");
        assert!(scan(dir.path(), false).candidates.is_empty());
    }

    #[test]
    fn non_recursive_only_scans_top_level() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("top.zip"), b"PK\x03\x04rest");
        write(&dir.path().join("nested/inner.zip"), b"PK\x03\x04rest");

        let top = scan(dir.path(), false);
        assert_eq!(top.candidates.len(), 1);
        assert_eq!(top.candidates[0].source, dir.path().join("top.zip"));

        let recursive = scan(dir.path(), true);
        assert_eq!(recursive.candidates.len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_files_and_directories_are_ignored() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("target.zip"), b"PK\x03\x04rest");
        symlink(dir.path().join("target.zip"), dir.path().join("link.zip")).unwrap();
        write(&dir.path().join("nested/inner.zip"), b"PK\x03\x04rest");
        symlink(dir.path().join("nested"), dir.path().join("nested-link")).unwrap();

        let outcome = scan(dir.path(), true);
        let names: Vec<_> = outcome
            .candidates
            .iter()
            .map(|candidate| {
                candidate
                    .source
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, vec!["inner.zip", "target.zip"]);
    }

    #[test]
    fn collision_plans_are_resolved_during_scan() {
        let dir = tempfile::tempdir().unwrap();
        write(&dir.path().join("photos.zip"), b"PK\x03\x04rest");
        write(&dir.path().join("photos.7z"), b"7z\xbc\xaf\x27\x1crest");
        let outcome = scan(dir.path(), false);
        assert_eq!(outcome.candidates.len(), 2);
        assert_eq!(
            outcome.candidates[0].output,
            dir.path().join("photos.7z.extracted")
        );
        assert_eq!(
            outcome.candidates[1].output,
            dir.path().join("photos.zip.extracted")
        );
    }

    #[test]
    fn sniffers_identify_all_magics() {
        assert_eq!(sniff_magic(b"PK\x03\x04"), Some(Format::Zip));
        assert_eq!(sniff_magic(b"7z\xbc\xaf\x27\x1c"), Some(Format::SevenZ));
        assert_eq!(sniff_magic(b"Rar!\x1a\x07\x00"), Some(Format::Rar));
        assert_eq!(sniff_magic(b"Rar!\x1a\x07\x01\x00"), Some(Format::Rar));
        assert_eq!(sniff_magic(b"\x1f\x8b"), Some(Format::Gzip));
        assert_eq!(sniff_magic(b"BZh"), Some(Format::Bzip2));
        assert_eq!(sniff_magic(b"\xfd7zXZ\x00"), Some(Format::Xz));
        assert_eq!(sniff_magic(b"\x28\xb5\x2f\xfd"), Some(Format::Zstd));
        assert_eq!(sniff_magic(&fake_tar(b"")), Some(Format::Tar));
        assert_eq!(sniff_magic(b"nope"), None);
    }
}
