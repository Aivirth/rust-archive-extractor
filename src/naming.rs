use std::borrow::Cow;
use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use crate::model::{Candidate, OutputKind};

/// Known archive suffixes, longest first.
pub const KNOWN_SUFFIXES: &[&str] = &[
    ".tar.bz2", ".tar.zst", ".tar.gz", ".tar.xz", ".tbz2", ".tzst", ".tgz", ".tbz", ".txz", ".zip",
    ".7z", ".rar", ".tar", ".gz", ".bz2", ".xz", ".zst",
];

/// A filename split into the part before a known archive suffix and the suffix.
#[derive(Debug, Clone)]
pub struct SuffixMatch {
    pub suffix: &'static str,
    /// The filename with the suffix removed. May be empty for names like `.zip`.
    pub stem: OsString,
}

/// Split a filename at its longest known archive suffix, case-insensitively.
pub fn split_suffix(name: &OsStr) -> Option<SuffixMatch> {
    let bytes = os_bytes(name);
    for suffix in KNOWN_SUFFIXES {
        if bytes.len() >= suffix.len()
            && bytes[bytes.len() - suffix.len()..].eq_ignore_ascii_case(suffix.as_bytes())
        {
            let stem = bytes_to_os(&bytes[..bytes.len() - suffix.len()]);
            return Some(SuffixMatch { suffix, stem });
        }
    }
    None
}

/// Return the archive suffix a filename claims, if any.
pub fn matched_suffix(name: &OsStr) -> Option<&'static str> {
    split_suffix(name).map(|matched| matched.suffix)
}

/// Output path for a container archive: sibling folder named after the source.
pub fn container_output(source: &Path) -> PathBuf {
    let name = source.file_name().unwrap_or_else(|| OsStr::new(""));
    let parent = source.parent().unwrap_or_else(|| Path::new(""));
    match split_suffix(name) {
        Some(matched) if !matched.stem.is_empty() => parent.join(matched.stem),
        _ => parent.join(append_extracted(name)),
    }
}

/// Output path for a single-stream archive: sibling file with the suffix stripped.
pub fn single_output(source: &Path) -> PathBuf {
    let name = source.file_name().unwrap_or_else(|| OsStr::new(""));
    let parent = source.parent().unwrap_or_else(|| Path::new(""));
    match split_suffix(name) {
        Some(matched) if !matched.stem.is_empty() => parent.join(matched.stem),
        _ => parent.join(append_extracted(name)),
    }
}

/// Apply collision disambiguation to a whole candidate list.
///
/// A colliding candidate first switches to its full filename. If that still
/// equals any candidate's source path (it always does for containers, because
/// the root would replace the source file) or another output, `.extracted` is
/// appended. A third collision is a plan error.
pub fn resolve_collisions(candidates: &mut [Candidate]) {
    let source_set: HashSet<PathBuf> = candidates.iter().map(|c| c.source.clone()).collect();
    let base_outputs: Vec<PathBuf> = candidates.iter().map(|c| c.output.clone()).collect();

    let mut colliding = vec![false; candidates.len()];
    for (index, candidate) in candidates.iter().enumerate() {
        let output = &candidate.output;
        let shares_output = base_outputs
            .iter()
            .enumerate()
            .any(|(other, path)| other != index && path == output);
        let hits_other_source = candidates
            .iter()
            .enumerate()
            .any(|(other, other_candidate)| other != index && other_candidate.source == *output);
        colliding[index] = shares_output || hits_other_source;
    }

    for (index, candidate) in candidates.iter_mut().enumerate() {
        if !colliding[index] {
            continue;
        }
        let name = candidate
            .source
            .file_name()
            .unwrap_or_else(|| OsStr::new(""));
        let parent = candidate.output.parent().unwrap_or_else(|| Path::new(""));
        candidate.output = match candidate.output_kind {
            OutputKind::Container => parent.join(name),
            OutputKind::SingleFile => parent.join(append_extracted(name)),
        };
    }

    // Resolve any remaining collision deterministically.
    for index in 0..candidates.len() {
        if !colliding[index] {
            continue;
        }
        let mut appended = false;
        loop {
            let output = candidates[index].output.clone();
            let shares_output = candidates
                .iter()
                .enumerate()
                .any(|(other, candidate)| other != index && candidate.output == output);
            let hits_source = source_set.contains(&output);
            if !shares_output && !hits_source {
                break;
            }
            if appended {
                candidates[index].plan_error = Some(format!(
                    "output collision: {} is claimed by multiple archives",
                    output.display()
                ));
                break;
            }
            let name = output.file_name().unwrap_or_else(|| OsStr::new(""));
            let parent = output.parent().unwrap_or_else(|| Path::new(""));
            candidates[index].output = parent.join(append_extracted(name));
            appended = true;
        }
    }
}

fn append_extracted(name: &OsStr) -> OsString {
    let mut value = name.to_os_string();
    value.push(".extracted");
    value
}

#[cfg(unix)]
fn os_bytes(value: &OsStr) -> Cow<'_, [u8]> {
    use std::os::unix::ffi::OsStrExt;
    Cow::Borrowed(value.as_bytes())
}

#[cfg(not(unix))]
fn os_bytes(value: &OsStr) -> Cow<'_, [u8]> {
    Cow::Owned(value.to_string_lossy().into_owned().into_bytes())
}

#[cfg(unix)]
fn bytes_to_os(bytes: &[u8]) -> OsString {
    use std::os::unix::ffi::OsStringExt;
    OsString::from_vec(bytes.to_vec())
}

#[cfg(not(unix))]
fn bytes_to_os(bytes: &[u8]) -> OsString {
    OsString::from(String::from_utf8_lossy(bytes).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Format;
    use crate::model::OutputKind;

    fn container(source: &str, format: Format) -> Candidate {
        let source = PathBuf::from(source);
        Candidate {
            output: container_output(&source),
            source,
            format,
            output_kind: OutputKind::Container,
            plan_error: None,
        }
    }

    fn stream(source: &str, format: Format) -> Candidate {
        let source = PathBuf::from(source);
        Candidate {
            output: single_output(&source),
            source,
            format,
            output_kind: OutputKind::SingleFile,
            plan_error: None,
        }
    }

    #[test]
    fn strips_simple_and_compound_suffixes() {
        assert_eq!(
            container_output(Path::new("/x/photos.zip")),
            PathBuf::from("/x/photos")
        );
        assert_eq!(
            container_output(Path::new("/x/photos.tar.gz")),
            PathBuf::from("/x/photos")
        );
        assert_eq!(
            container_output(Path::new("/x/photos.TAR.BZ2")),
            PathBuf::from("/x/photos")
        );
        assert_eq!(
            container_output(Path::new("/x/photos.tgz")),
            PathBuf::from("/x/photos")
        );
    }

    #[test]
    fn extensionless_container_gets_extracted_suffix() {
        assert_eq!(
            container_output(Path::new("/x/archive")),
            PathBuf::from("/x/archive.extracted")
        );
    }

    #[test]
    fn empty_stem_uses_full_filename() {
        assert_eq!(
            container_output(Path::new("/x/.zip")),
            PathBuf::from("/x/.zip.extracted")
        );
        assert_eq!(
            single_output(Path::new("/x/.gz")),
            PathBuf::from("/x/.gz.extracted")
        );
    }

    #[test]
    fn single_stream_strips_suffix() {
        assert_eq!(
            single_output(Path::new("/x/notes.txt.gz")),
            PathBuf::from("/x/notes.txt")
        );
        assert_eq!(
            single_output(Path::new("/x/notes.txt.GZ")),
            PathBuf::from("/x/notes.txt")
        );
        assert_eq!(
            single_output(Path::new("/x/backup")),
            PathBuf::from("/x/backup.extracted")
        );
    }

    #[test]
    fn container_and_stream_share_naming_rule() {
        assert_eq!(
            container_output(Path::new("/x/data.tar.zst")),
            PathBuf::from("/x/data")
        );
        assert_eq!(
            single_output(Path::new("/x/data.zst")),
            PathBuf::from("/x/data")
        );
    }

    #[test]
    fn colliding_containers_use_full_filename_then_extracted() {
        let mut candidates = vec![
            container("/x/photos.zip", Format::Zip),
            container("/x/photos.7z", Format::SevenZ),
        ];
        resolve_collisions(&mut candidates);
        assert_eq!(
            candidates[0].output,
            PathBuf::from("/x/photos.zip.extracted")
        );
        assert_eq!(
            candidates[1].output,
            PathBuf::from("/x/photos.7z.extracted")
        );
        assert!(candidates.iter().all(|c| c.plan_error.is_none()));
        assert_ne!(candidates[0].output, candidates[1].output);
    }

    #[test]
    fn colliding_streams_use_full_filename() {
        let mut candidates = vec![
            stream("/x/notes.txt.gz", Format::Gzip),
            stream("/x/notes.txt.bz2", Format::Bzip2),
        ];
        resolve_collisions(&mut candidates);
        assert_eq!(
            candidates[0].output,
            PathBuf::from("/x/notes.txt.gz.extracted")
        );
        assert_eq!(
            candidates[1].output,
            PathBuf::from("/x/notes.txt.bz2.extracted")
        );
    }

    #[test]
    fn output_that_would_overwrite_another_source_is_disambiguated() {
        let mut candidates = vec![
            container("/x/photos.zip", Format::Zip),
            container("/x/photos", Format::Zip),
        ];
        // The second is an extensionless archive whose output is photos.extracted.
        assert_eq!(candidates[0].output, PathBuf::from("/x/photos"));
        assert_eq!(candidates[1].output, PathBuf::from("/x/photos.extracted"));
        resolve_collisions(&mut candidates);
        assert_eq!(
            candidates[0].output,
            PathBuf::from("/x/photos.zip.extracted")
        );
        assert_eq!(candidates[1].output, PathBuf::from("/x/photos.extracted"));
    }

    #[test]
    fn container_and_stream_collision_is_resolved() {
        let mut candidates = vec![
            container("/x/data.zip", Format::Zip),
            stream("/x/data.gz", Format::Gzip),
        ];
        assert_eq!(candidates[0].output, PathBuf::from("/x/data"));
        assert_eq!(candidates[1].output, PathBuf::from("/x/data"));
        resolve_collisions(&mut candidates);
        assert_eq!(candidates[0].output, PathBuf::from("/x/data.zip.extracted"));
        assert_eq!(candidates[1].output, PathBuf::from("/x/data.gz.extracted"));
    }

    #[cfg(unix)]
    #[test]
    fn preserves_non_utf8_names() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let name = OsString::from_vec(b"photo\xff.zip".to_vec());
        let source = Path::new("/x").join(&name);
        let output = container_output(&source);
        assert_eq!(output.parent().unwrap(), Path::new("/x"));
        assert_eq!(output.file_name().unwrap().as_bytes(), b"photo\xff");
    }
}
