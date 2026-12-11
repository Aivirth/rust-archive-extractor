use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// A sanitized archive-relative path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedPath {
    pub relative: PathBuf,
    /// True when non-UTF8 bytes had to be replaced (non-Unix only).
    pub lossy: bool,
}

/// A validated symlink target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidSymlink {
    /// The target to write into the link, with separators normalized.
    pub target: PathBuf,
    /// The root-relative path the link resolves to.
    pub effective: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PathError {
    #[error("absolute archive path")]
    Absolute,
    #[error("drive or UNC prefix")]
    Prefix,
    #[error("NUL byte in path")]
    Nul,
    #[error("parent traversal (`..`)")]
    ParentTraversal,
    #[error("empty archive path")]
    Empty,
    #[error("absolute symlink target")]
    AbsoluteSymlink,
    #[error("symlink target escapes the extraction root")]
    SymlinkEscape,
    #[error("empty symlink target")]
    EmptySymlink,
}

/// Validate and normalize an archive entry path.
///
/// Both `/` and `\` are treated as separators. Absolute paths, drive/UNC
/// prefixes, NUL bytes, and any `..` component are rejected.
pub fn sanitize(path: &Path) -> Result<SanitizedPath, PathError> {
    let (bytes, lossy) = path_bytes(path);
    if bytes.contains(&0) {
        return Err(PathError::Nul);
    }
    let normalized = normalize_separators(&bytes);
    if normalized.first() == Some(&b'/') {
        return Err(PathError::Absolute);
    }
    if has_drive_prefix(&normalized) {
        return Err(PathError::Prefix);
    }

    let mut components: Vec<&[u8]> = Vec::new();
    for component in normalized.split(|byte| *byte == b'/') {
        match component {
            b"" | b"." => {}
            b".." => return Err(PathError::ParentTraversal),
            other => components.push(other),
        }
    }

    let relative = join_components(&components, lossy);
    Ok(SanitizedPath { relative, lossy })
}

/// Validate a symlink target against the link's location inside the root.
///
/// The target must be relative and, after applying `..`, must stay inside the
/// extraction root. The returned `target` preserves the recorded relative
/// target so the link resolves correctly; `effective` is the normalized
/// root-relative destination used for the containment check.
pub fn validate_symlink_target(
    link_relative: &Path,
    target: &Path,
) -> Result<ValidSymlink, PathError> {
    let (target_bytes, lossy) = path_bytes(target);
    if target_bytes.is_empty() {
        return Err(PathError::EmptySymlink);
    }
    if target_bytes.contains(&0) {
        return Err(PathError::Nul);
    }
    let normalized = normalize_separators(&target_bytes);
    if normalized.first() == Some(&b'/') {
        return Err(PathError::AbsoluteSymlink);
    }
    if has_drive_prefix(&normalized) {
        return Err(PathError::AbsoluteSymlink);
    }

    let mut target_components: Vec<&[u8]> = Vec::new();
    for component in normalized.split(|byte| *byte == b'/') {
        match component {
            b"" | b"." => {}
            other => target_components.push(other),
        }
    }
    if target_components.is_empty() {
        return Err(PathError::EmptySymlink);
    }

    let (link_bytes, _) = path_bytes(link_relative);
    let mut effective: Vec<&[u8]> = link_bytes
        .split(|byte| *byte == b'/')
        .filter(|component| !component.is_empty() && *component != b".")
        .collect();
    effective.pop(); // The link's own name is not part of its parent.

    for component in &target_components {
        if *component == b".." {
            if effective.pop().is_none() {
                return Err(PathError::SymlinkEscape);
            }
        } else {
            effective.push(component);
        }
    }

    let target_path = join_components(&target_components, lossy);
    let effective_path = join_components(&effective, false);
    Ok(ValidSymlink {
        target: target_path,
        effective: effective_path,
    })
}

/// True when the path has a Windows drive prefix at the start, such as `C:`.
pub fn has_drive_prefix(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
}

fn normalize_separators(bytes: &[u8]) -> Cow<'_, [u8]> {
    if bytes.contains(&b'\\') {
        Cow::Owned(
            bytes
                .iter()
                .map(|byte| if *byte == b'\\' { b'/' } else { *byte })
                .collect(),
        )
    } else {
        Cow::Borrowed(bytes)
    }
}

#[cfg(unix)]
fn path_bytes(path: &Path) -> (Cow<'_, [u8]>, bool) {
    use std::os::unix::ffi::OsStrExt;
    (Cow::Borrowed(path.as_os_str().as_bytes()), false)
}

#[cfg(not(unix))]
fn path_bytes(path: &Path) -> (Cow<'_, [u8]>, bool) {
    match path.to_str() {
        Some(value) => (Cow::Borrowed(value.as_bytes()), false),
        None => (
            Cow::Owned(path.to_string_lossy().into_owned().into_bytes()),
            true,
        ),
    }
}

#[cfg(unix)]
fn join_components(components: &[&[u8]], _lossy: bool) -> PathBuf {
    use std::os::unix::ffi::OsStrExt;
    components
        .iter()
        .fold(PathBuf::new(), |mut path, component| {
            path.push(OsStr::from_bytes(component));
            path
        })
}

#[cfg(not(unix))]
fn join_components(components: &[&[u8]], _lossy: bool) -> PathBuf {
    use std::ffi::OsString;
    components
        .iter()
        .fold(PathBuf::new(), |mut path, component| {
            path.push(OsString::from(
                String::from_utf8_lossy(component).into_owned(),
            ));
            path
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sanitize_str(value: &str) -> Result<PathBuf, PathError> {
        sanitize(Path::new(value)).map(|path| path.relative)
    }

    #[test]
    fn accepts_plain_and_nested_paths() {
        assert_eq!(sanitize_str("a.txt").unwrap(), PathBuf::from("a.txt"));
        assert_eq!(
            sanitize_str("dir/sub/a.txt").unwrap(),
            PathBuf::from("dir/sub/a.txt")
        );
    }

    #[test]
    fn drops_dot_and_empty_components() {
        assert_eq!(sanitize_str("./a//b/./c").unwrap(), PathBuf::from("a/b/c"));
        assert_eq!(sanitize_str(".").unwrap(), PathBuf::new());
    }

    #[test]
    fn rejects_parent_traversal() {
        assert_eq!(sanitize_str("../evil"), Err(PathError::ParentTraversal));
        assert_eq!(
            sanitize_str("a/../../evil"),
            Err(PathError::ParentTraversal)
        );
    }

    #[test]
    fn treats_backslashes_as_separators() {
        assert_eq!(
            sanitize_str(r"a\..\..\evil"),
            Err(PathError::ParentTraversal)
        );
        assert_eq!(
            sanitize_str(r"dir\file.txt").unwrap(),
            PathBuf::from("dir/file.txt")
        );
    }

    #[test]
    fn rejects_absolute_and_prefixed_paths() {
        assert_eq!(sanitize_str("/etc/passwd"), Err(PathError::Absolute));
        assert_eq!(sanitize_str(r"\windows\system32"), Err(PathError::Absolute));
        assert_eq!(sanitize_str(r"C:\evil"), Err(PathError::Prefix));
        assert_eq!(sanitize_str(r"\\server\share"), Err(PathError::Absolute));
    }

    #[test]
    fn rejects_nul() {
        assert_eq!(sanitize_str("bad\0name"), Err(PathError::Nul));
    }

    #[cfg(unix)]
    #[test]
    fn preserves_non_utf8_bytes() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;
        let raw = OsString::from_vec(b"dir/\xff\xfe.txt".to_vec());
        let path = sanitize(Path::new(&raw)).unwrap();
        use std::os::unix::ffi::OsStrExt;
        assert_eq!(path.relative.as_os_str().as_bytes(), b"dir/\xff\xfe.txt");
    }

    #[test]
    fn accepts_in_root_symlink_targets() {
        let checked =
            validate_symlink_target(Path::new("dir/link"), Path::new("../target")).unwrap();
        assert_eq!(checked.target, PathBuf::from("../target"));
        assert_eq!(checked.effective, PathBuf::from("target"));
    }

    #[test]
    fn accepts_nested_symlink_targets() {
        let checked = validate_symlink_target(Path::new("link"), Path::new("sub/target")).unwrap();
        assert_eq!(checked.target, PathBuf::from("sub/target"));
        assert_eq!(checked.effective, PathBuf::from("sub/target"));
    }

    #[test]
    fn rejects_escaping_symlink_targets() {
        assert_eq!(
            validate_symlink_target(Path::new("link"), Path::new("../../etc/passwd")),
            Err(PathError::SymlinkEscape)
        );
        assert_eq!(
            validate_symlink_target(Path::new("dir/link"), Path::new("../../etc/passwd")),
            Err(PathError::SymlinkEscape)
        );
    }

    #[test]
    fn rejects_absolute_symlink_targets() {
        assert_eq!(
            validate_symlink_target(Path::new("link"), Path::new("/etc/passwd")),
            Err(PathError::AbsoluteSymlink)
        );
        assert_eq!(
            validate_symlink_target(Path::new("link"), Path::new(r"C:\Windows")),
            Err(PathError::AbsoluteSymlink)
        );
    }

    #[test]
    fn rejects_empty_symlink_targets() {
        assert_eq!(
            validate_symlink_target(Path::new("link"), Path::new("")),
            Err(PathError::EmptySymlink)
        );
    }
}
