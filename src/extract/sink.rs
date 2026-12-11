use std::fs::{self, File, FileTimes, Permissions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use tempfile::NamedTempFile;

use crate::extract::path;
use crate::extract::{RunControl, display_path, is_storage_full};
use crate::model::{EntryMeta, SkipReason, SkippedEntry};

/// Outcome of planning a file destination, before any temp file exists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilePlan {
    /// Write to this path; the caller supplies a fully written temp file.
    Write {
        final_path: PathBuf,
        relative: PathBuf,
    },
    /// A matching file was already present and was trusted.
    Resumed,
    /// The entry was skipped; the sink already recorded the reason.
    Skipped,
}

/// Outcome of asking the sink to start a file entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BeginFile {
    /// The sink is ready for data; use `copy_from`/`write_all`, then `commit`.
    Write,
    /// A matching file was already present and was trusted.
    Resumed,
    /// The entry was skipped; the sink already recorded the reason.
    Skipped,
}

/// A failure that affects the whole archive or the whole run.
#[derive(Debug, thiserror::Error)]
pub enum SinkError {
    #[error("run interrupted")]
    Interrupted,
    #[error("storage full")]
    StorageFull,
    #[error("{0}")]
    Archive(String),
}

/// Failure while streaming entry data.
#[derive(Debug)]
pub enum CopyError {
    StorageFull,
    Io(io::Error),
}

impl From<io::Error> for CopyError {
    fn from(error: io::Error) -> Self {
        if is_storage_full(&error) {
            Self::StorageFull
        } else {
            Self::Io(error)
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SinkStats {
    pub entries_ok: u64,
    pub entries_resumed: u64,
    pub entries_skipped: u64,
}

impl SinkStats {
    pub fn total(&self) -> u64 {
        self.entries_ok + self.entries_skipped
    }
}

/// Final counters and diagnostics from one sink.
#[derive(Debug, Default, Clone)]
pub struct SinkSummary {
    pub stats: SinkStats,
    pub skipped: Vec<SkippedEntry>,
    pub warnings: Vec<String>,
    pub root_created: bool,
}

struct ActiveFile {
    temp: NamedTempFile,
    final_path: PathBuf,
    relative: PathBuf,
    written: u64,
}

struct DirRecord {
    relative: PathBuf,
    mode: Option<u32>,
    mtime: Option<SystemTime>,
}

type ProgressCallback = Box<dyn FnMut(SinkStats, &Path) + Send>;

enum ParentError {
    Unsafe(String),
    Conflict(String),
    Io(io::Error),
}

/// The single place where entries become filesystem objects.
pub struct EntrySink {
    root: PathBuf,
    overwrite: bool,
    control: Arc<RunControl>,
    stats: SinkStats,
    skipped: Vec<SkippedEntry>,
    warnings: Vec<String>,
    root_ready: bool,
    root_created: bool,
    had_output: bool,
    active: Option<ActiveFile>,
    dirs: Vec<DirRecord>,
    progress: Option<ProgressCallback>,
}

impl EntrySink {
    pub fn new(root: PathBuf, overwrite: bool, control: Arc<RunControl>) -> Self {
        Self {
            root,
            overwrite,
            control,
            stats: SinkStats::default(),
            skipped: Vec::new(),
            warnings: Vec::new(),
            root_ready: false,
            root_created: false,
            had_output: false,
            active: None,
            dirs: Vec::new(),
            progress: None,
        }
    }

    /// Install a callback invoked after each file or skip is recorded.
    pub fn set_progress(&mut self, callback: ProgressCallback) {
        self.progress = Some(callback);
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn stats(&self) -> SinkStats {
        self.stats
    }

    pub fn is_empty(&self) -> bool {
        self.stats.entries_ok == 0 && self.stats.entries_skipped == 0
    }

    /// Create the extraction root now. Used for valid empty archives and as a
    /// early archive-level check before any entry is written.
    pub fn ensure_root(&mut self) -> Result<(), SinkError> {
        if self.root_ready {
            return Ok(());
        }
        match fs::symlink_metadata(&self.root) {
            Ok(metadata) if metadata.file_type().is_symlink() => Err(SinkError::Archive(format!(
                "extraction root is a symlink: {}",
                self.root.display()
            ))),
            Ok(metadata) if metadata.is_dir() => {
                self.root_ready = true;
                Ok(())
            }
            Ok(_) => Err(SinkError::Archive(format!(
                "extraction root exists and is not a directory: {}",
                self.root.display()
            ))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Err(error) = create_dir(&self.root) {
                    if error.kind() == io::ErrorKind::AlreadyExists {
                        return self.ensure_root();
                    }
                    if is_storage_full(&error) {
                        return Err(SinkError::StorageFull);
                    }
                    return Err(SinkError::Archive(format!(
                        "cannot create extraction root {}: {error}",
                        self.root.display()
                    )));
                }
                self.root_created = true;
                self.root_ready = true;
                Ok(())
            }
            Err(error) => Err(SinkError::Archive(format!(
                "cannot inspect extraction root {}: {error}",
                self.root.display()
            ))),
        }
    }

    pub fn begin_file(&mut self, meta: &EntryMeta) -> Result<BeginFile, SinkError> {
        let plan = self.plan_file(meta)?;
        let (final_path, relative) = match plan {
            FilePlan::Resumed => return Ok(BeginFile::Resumed),
            FilePlan::Skipped => return Ok(BeginFile::Skipped),
            FilePlan::Write {
                final_path,
                relative,
            } => (final_path, relative),
        };

        let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
        let temp = match tempfile::Builder::new()
            .prefix(".archive-extractor-")
            .tempfile_in(parent)
        {
            Ok(temp) => temp,
            Err(error) => {
                if is_storage_full(&error) {
                    return Err(SinkError::StorageFull);
                }
                self.record_skip(&relative, SkipReason::Io, error.to_string());
                return Ok(BeginFile::Skipped);
            }
        };

        self.active = Some(ActiveFile {
            temp,
            final_path,
            relative,
            written: 0,
        });
        Ok(BeginFile::Write)
    }

    /// Resolve path safety, parent directories, resume, and conflicts without
    /// creating a temp file. Backends that write through an external library
    /// use this and then `commit_external`.
    pub fn plan_file(&mut self, meta: &EntryMeta) -> Result<FilePlan, SinkError> {
        if self.control.checkpoint() {
            return Err(SinkError::Interrupted);
        }
        let sanitized = match path::sanitize(&meta.path) {
            Ok(sanitized) => sanitized,
            Err(error) => {
                self.record_skip(&meta.path, SkipReason::UnsafePath, error.to_string());
                return Ok(FilePlan::Skipped);
            }
        };
        if sanitized.lossy {
            self.warn(format!(
                "{}: non-UTF8 path decoded lossily",
                display_path(&meta.path)
            ));
        }
        if sanitized.relative.as_os_str().is_empty() {
            self.record_skip(
                &meta.path,
                SkipReason::UnsafePath,
                "empty path for a file entry",
            );
            return Ok(FilePlan::Skipped);
        }

        self.ensure_root()?;
        if let Err(error) = self.ensure_parent_dirs(sanitized.relative.parent()) {
            self.record_parent_error(&sanitized.relative, error);
            return Ok(FilePlan::Skipped);
        }

        let final_path = self.root.join(&sanitized.relative);
        match fs::symlink_metadata(&final_path) {
            Ok(existing) if existing.is_dir() => {
                self.record_skip(
                    &sanitized.relative,
                    SkipReason::Conflict,
                    "a directory exists where a file entry was expected",
                );
                return Ok(FilePlan::Skipped);
            }
            Ok(existing)
                if !self.overwrite
                    && existing.is_file()
                    && meta.size.is_some()
                    && Some(existing.len()) == meta.size =>
            {
                self.stats.entries_ok += 1;
                self.stats.entries_resumed += 1;
                self.had_output = true;
                self.notify_progress(&sanitized.relative);
                return Ok(FilePlan::Resumed);
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                self.record_skip(&sanitized.relative, SkipReason::Io, error.to_string());
                return Ok(FilePlan::Skipped);
            }
        }

        Ok(FilePlan::Write {
            final_path,
            relative: sanitized.relative,
        })
    }

    /// Commit a temp file written by an external library (for example UnRAR).
    pub fn commit_external(
        &mut self,
        meta: &EntryMeta,
        temp: &Path,
        final_path: &Path,
        relative: &Path,
    ) -> Result<(), SinkError> {
        let size = match fs::metadata(temp) {
            Ok(metadata) => metadata.len(),
            Err(error) => {
                if is_storage_full(&error) {
                    return Err(SinkError::StorageFull);
                }
                let _ = fs::remove_file(temp);
                self.record_skip(relative, SkipReason::Io, error.to_string());
                return Ok(());
            }
        };
        if let Some(expected) = meta.size
            && size != expected
        {
            let _ = fs::remove_file(temp);
            self.record_skip(
                relative,
                SkipReason::Io,
                format!("size mismatch: expected {expected} bytes, wrote {size}"),
            );
            return Ok(());
        }

        let mode = meta.mode.filter(|mode| *mode != 0).unwrap_or(0o644) & 0o777;
        if let Err(error) = apply_mode(temp, mode) {
            self.warn(format!(
                "{}: cannot apply mode {mode:o}: {error}",
                display_path(relative)
            ));
        }
        if let Some(mtime) = meta.mtime
            && let Err(error) = set_mtime(temp, mtime)
        {
            self.warn(format!(
                "{}: cannot apply mtime: {error}",
                display_path(relative)
            ));
        }

        match fs::rename(temp, final_path) {
            Ok(()) => {
                self.stats.entries_ok += 1;
                self.had_output = true;
                self.notify_progress(relative);
                Ok(())
            }
            Err(error) => {
                let _ = fs::remove_file(temp);
                if is_storage_full(&error) {
                    return Err(SinkError::StorageFull);
                }
                self.record_skip(relative, SkipReason::Io, error.to_string());
                Ok(())
            }
        }
    }

    pub fn copy_from(&mut self, reader: &mut dyn Read) -> Result<u64, CopyError> {
        let active = self
            .active
            .as_mut()
            .expect("copy_from called without an active file");
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = reader.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            active
                .temp
                .as_file_mut()
                .write_all(&buffer[..read])
                .map_err(CopyError::from)?;
            active.written += read as u64;
        }
        Ok(active.written)
    }

    pub fn write_all(&mut self, bytes: &[u8]) -> Result<(), CopyError> {
        let active = self
            .active
            .as_mut()
            .expect("write_all called without an active file");
        active
            .temp
            .as_file_mut()
            .write_all(bytes)
            .map_err(CopyError::from)?;
        active.written += bytes.len() as u64;
        Ok(())
    }

    pub fn commit(&mut self, meta: &EntryMeta) -> Result<(), SinkError> {
        let Some(mut active) = self.active.take() else {
            return Ok(());
        };

        if let Some(expected) = meta.size
            && active.written != expected
        {
            self.record_skip(
                &active.relative,
                SkipReason::Io,
                format!(
                    "size mismatch: expected {expected} bytes, wrote {}",
                    active.written
                ),
            );
            return Ok(());
        }

        if let Err(error) = active.temp.as_file_mut().flush() {
            if is_storage_full(&error) {
                return Err(SinkError::StorageFull);
            }
            self.record_skip(&active.relative, SkipReason::Io, error.to_string());
            return Ok(());
        }

        let mode = meta.mode.filter(|mode| *mode != 0).unwrap_or(0o644) & 0o777;
        if let Err(error) = apply_mode(active.temp.path(), mode) {
            self.warn(format!(
                "{}: cannot apply mode {mode:o}: {error}",
                display_path(&active.relative)
            ));
        }
        if let Some(mtime) = meta.mtime
            && let Err(error) = set_mtime(active.temp.path(), mtime)
        {
            self.warn(format!(
                "{}: cannot apply mtime: {error}",
                display_path(&active.relative)
            ));
        }

        match active.temp.persist(&active.final_path) {
            Ok(_) => {
                self.stats.entries_ok += 1;
                self.had_output = true;
                self.notify_progress(&active.relative);
                Ok(())
            }
            Err(error) => {
                if is_storage_full(&error.error) {
                    return Err(SinkError::StorageFull);
                }
                self.record_skip(
                    &active.relative,
                    SkipReason::Io,
                    format!("cannot commit file: {}", error.error),
                );
                Ok(())
            }
        }
    }

    /// Drop the active temp file and record the entry as skipped.
    pub fn fail_current(&mut self, reason: SkipReason, detail: impl Into<String>) {
        if let Some(active) = self.active.take() {
            self.record_skip(&active.relative, reason, detail.into());
        }
    }

    /// Record a skipped entry without touching the filesystem.
    pub fn skip(&mut self, path: &Path, reason: SkipReason, detail: impl Into<String>) {
        self.record_skip(path, reason, detail.into());
    }

    /// Account for entries that were never individually visited, such as the
    /// unseen tail of an abandoned solid block.
    pub fn add_unseen_skipped(&mut self, count: u64, detail: impl Into<String>) {
        if count == 0 {
            return;
        }
        self.stats.entries_skipped += count;
        self.skipped.push(SkippedEntry::new(
            format!("<{count} entries in abandoned block>"),
            SkipReason::Crc,
            detail.into(),
        ));
    }

    pub fn add_dir(&mut self, meta: &EntryMeta) -> Result<(), SinkError> {
        if self.control.checkpoint() {
            return Err(SinkError::Interrupted);
        }
        let sanitized = match path::sanitize(&meta.path) {
            Ok(sanitized) => sanitized,
            Err(error) => {
                self.warn(format!(
                    "{}: directory skipped: {error}",
                    display_path(&meta.path)
                ));
                return Ok(());
            }
        };
        if sanitized.lossy {
            self.warn(format!(
                "{}: non-UTF8 path decoded lossily",
                display_path(&meta.path)
            ));
        }
        self.ensure_root()?;
        if sanitized.relative.as_os_str().is_empty() {
            self.dirs.push(DirRecord {
                relative: PathBuf::new(),
                mode: meta.mode,
                mtime: meta.mtime,
            });
            return Ok(());
        }

        if let Err(error) = self.ensure_parent_dirs(sanitized.relative.parent()) {
            match error {
                ParentError::Unsafe(detail) => self.warn(format!(
                    "{}: directory skipped: {detail}",
                    display_path(&sanitized.relative)
                )),
                ParentError::Conflict(detail) => self.warn(format!(
                    "{}: directory skipped: {detail}",
                    display_path(&sanitized.relative)
                )),
                ParentError::Io(error) => {
                    if is_storage_full(&error) {
                        return Err(SinkError::StorageFull);
                    }
                    self.warn(format!(
                        "{}: directory skipped: {error}",
                        display_path(&sanitized.relative)
                    ));
                }
            }
            return Ok(());
        }

        let full = self.root.join(&sanitized.relative);
        match fs::symlink_metadata(&full) {
            Ok(existing) if existing.file_type().is_symlink() => {
                self.warn(format!(
                    "{}: directory skipped: an intermediate path is a symlink",
                    display_path(&sanitized.relative)
                ));
                return Ok(());
            }
            Ok(existing) if existing.is_dir() => {}
            Ok(_) => {
                self.warn(format!(
                    "{}: directory skipped: a file exists at that path",
                    display_path(&sanitized.relative)
                ));
                return Ok(());
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if let Err(error) = create_dir(&full) {
                    if is_storage_full(&error) {
                        return Err(SinkError::StorageFull);
                    }
                    self.warn(format!(
                        "{}: cannot create directory: {error}",
                        display_path(&sanitized.relative)
                    ));
                    return Ok(());
                }
            }
            Err(error) => {
                self.warn(format!(
                    "{}: cannot inspect directory: {error}",
                    display_path(&sanitized.relative)
                ));
                return Ok(());
            }
        }

        self.dirs.push(DirRecord {
            relative: sanitized.relative,
            mode: meta.mode,
            mtime: meta.mtime,
        });
        Ok(())
    }

    pub fn add_symlink(&mut self, meta: &EntryMeta, target: &Path) -> Result<(), SinkError> {
        if self.control.checkpoint() {
            return Err(SinkError::Interrupted);
        }
        let sanitized = match path::sanitize(&meta.path) {
            Ok(sanitized) => sanitized,
            Err(error) => {
                self.record_skip(&meta.path, SkipReason::UnsafePath, error.to_string());
                return Ok(());
            }
        };
        if sanitized.relative.as_os_str().is_empty() {
            self.record_skip(
                &meta.path,
                SkipReason::UnsafePath,
                "empty path for a symlink entry",
            );
            return Ok(());
        }
        let checked = match path::validate_symlink_target(&sanitized.relative, target) {
            Ok(checked) => checked,
            Err(error) => {
                self.record_skip(
                    &sanitized.relative,
                    SkipReason::UnsafePath,
                    error.to_string(),
                );
                return Ok(());
            }
        };

        self.ensure_root()?;
        if let Err(error) = self.ensure_parent_dirs(sanitized.relative.parent()) {
            self.record_parent_error(&sanitized.relative, error);
            return Ok(());
        }

        let final_path = self.root.join(&sanitized.relative);
        match fs::symlink_metadata(&final_path) {
            Ok(existing) if existing.is_dir() => {
                self.record_skip(
                    &sanitized.relative,
                    SkipReason::Conflict,
                    "a directory exists where a symlink entry was expected",
                );
                return Ok(());
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                self.record_skip(&sanitized.relative, SkipReason::Io, error.to_string());
                return Ok(());
            }
        }

        #[cfg(unix)]
        {
            match create_symlink_atomically(&checked.target, &final_path) {
                Ok(()) => {
                    self.stats.entries_ok += 1;
                    self.had_output = true;
                    self.notify_progress(&sanitized.relative);
                }
                Err(error) => {
                    if is_storage_full(&error) {
                        return Err(SinkError::StorageFull);
                    }
                    self.record_skip(&sanitized.relative, SkipReason::Io, error.to_string());
                }
            }
        }
        #[cfg(not(unix))]
        {
            let _ = checked;
            self.record_skip(
                &sanitized.relative,
                SkipReason::Unsupported,
                "symlinks are not supported on this platform",
            );
        }
        Ok(())
    }

    pub fn finish(&mut self) -> SinkSummary {
        self.active = None;
        self.dirs
            .sort_by_key(|record| std::cmp::Reverse(record.relative.components().count()));
        let dirs = std::mem::take(&mut self.dirs);
        for record in dirs {
            let full = if record.relative.as_os_str().is_empty() {
                self.root.clone()
            } else {
                self.root.join(&record.relative)
            };
            if !full.is_dir() {
                continue;
            }
            if let Some(mode) = record.mode {
                let mode = mode & 0o777;
                if let Err(error) = apply_mode(&full, mode) {
                    self.warn(format!(
                        "{}: cannot apply directory mode {mode:o}: {error}",
                        display_path(&record.relative)
                    ));
                }
            }
            if let Some(mtime) = record.mtime
                && let Err(error) = set_mtime(&full, mtime)
            {
                self.warn(format!(
                    "{}: cannot apply directory mtime: {error}",
                    display_path(&record.relative)
                ));
            }
        }

        if self.root_created
            && self.stats.entries_ok == 0
            && self.stats.entries_skipped > 0
            && !self.had_output
            && self.root.is_dir()
            && is_dir_empty(&self.root)
            && let Err(error) = fs::remove_dir(&self.root)
        {
            self.warn(format!(
                "cannot remove empty extraction root {}: {error}",
                self.root.display()
            ));
        }

        SinkSummary {
            stats: self.stats,
            skipped: std::mem::take(&mut self.skipped),
            warnings: std::mem::take(&mut self.warnings),
            root_created: self.root_created,
        }
    }

    /// Record a warning that should be shown to the user.
    pub fn add_warning(&mut self, message: impl Into<String>) {
        self.warn(message);
    }

    fn record_parent_error(&mut self, relative: &Path, error: ParentError) {
        match error {
            ParentError::Unsafe(detail) => {
                self.record_skip(relative, SkipReason::UnsafePath, detail)
            }
            ParentError::Conflict(detail) => {
                self.record_skip(relative, SkipReason::Conflict, detail)
            }
            ParentError::Io(error) => self.record_skip(relative, SkipReason::Io, error.to_string()),
        }
    }

    fn record_skip(&mut self, path: &Path, reason: SkipReason, detail: impl Into<String>) {
        self.stats.entries_skipped += 1;
        self.skipped
            .push(SkippedEntry::new(display_path(path), reason, detail.into()));
        self.notify_progress(path);
    }

    fn notify_progress(&mut self, path: &Path) {
        let stats = self.stats;
        if let Some(callback) = self.progress.as_mut() {
            callback(stats, path);
        }
    }

    fn warn(&mut self, message: impl Into<String>) {
        self.warnings.push(message.into());
    }

    fn ensure_parent_dirs(&self, relative_parent: Option<&Path>) -> Result<(), ParentError> {
        let Some(relative_parent) = relative_parent else {
            return Ok(());
        };
        let mut current = self.root.clone();
        for component in relative_parent.components() {
            current.push(component.as_os_str());
            match fs::symlink_metadata(&current) {
                Ok(metadata) if metadata.file_type().is_symlink() => {
                    return Err(ParentError::Unsafe(format!(
                        "intermediate path is a symlink: {}",
                        current.display()
                    )));
                }
                Ok(metadata) if metadata.is_dir() => {}
                Ok(_) => {
                    return Err(ParentError::Conflict(format!(
                        "a file exists where a directory is needed: {}",
                        current.display()
                    )));
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    if let Err(error) = create_dir(&current) {
                        if error.kind() == io::ErrorKind::AlreadyExists {
                            match fs::symlink_metadata(&current) {
                                Ok(metadata)
                                    if metadata.is_dir() && !metadata.file_type().is_symlink() => {}
                                Ok(metadata) if metadata.file_type().is_symlink() => {
                                    return Err(ParentError::Unsafe(format!(
                                        "intermediate path is a symlink: {}",
                                        current.display()
                                    )));
                                }
                                _ => {
                                    return Err(ParentError::Conflict(format!(
                                        "a file exists where a directory is needed: {}",
                                        current.display()
                                    )));
                                }
                            }
                            continue;
                        }
                        return Err(ParentError::Io(error));
                    }
                }
                Err(error) => return Err(ParentError::Io(error)),
            }
        }
        Ok(())
    }
}

fn set_mtime(path: &Path, mtime: SystemTime) -> io::Result<()> {
    let file = File::open(path)?;
    file.set_times(FileTimes::new().set_modified(mtime))
}

#[cfg(unix)]
fn create_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o755).create(path)
}

#[cfg(not(unix))]
fn create_dir(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

#[cfg(unix)]
fn apply_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn apply_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn create_symlink_atomically(target: &Path, final_path: &Path) -> io::Result<()> {
    use std::os::unix::fs::symlink;
    let parent = final_path.parent().unwrap_or_else(|| Path::new("."));
    let temp = tempfile::Builder::new()
        .prefix(".archive-extractor-link-")
        .tempfile_in(parent)?;
    let temp_path = temp.into_temp_path();
    let temp_buffer = temp_path.to_path_buf();
    temp_path.close()?;
    symlink(target, &temp_buffer)?;
    match fs::rename(&temp_buffer, final_path) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&temp_buffer);
            Err(error)
        }
    }
}

fn is_dir_empty(path: &Path) -> bool {
    match fs::read_dir(path) {
        Ok(mut entries) => entries.next().is_none(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EntryKind;
    use std::io::Cursor;
    use std::os::unix::fs::PermissionsExt;

    fn test_sink(root: &Path, overwrite: bool) -> EntrySink {
        EntrySink::new(root.to_path_buf(), overwrite, Arc::new(RunControl::new()))
    }

    fn file_meta(path: &str, size: u64) -> EntryMeta {
        EntryMeta {
            path: PathBuf::from(path),
            kind: EntryKind::File,
            size: Some(size),
            mode: None,
            mtime: None,
            has_checksum: true,
        }
    }

    fn write_entry(sink: &mut EntrySink, meta: &EntryMeta, data: &[u8]) {
        assert_eq!(sink.begin_file(meta).unwrap(), BeginFile::Write);
        let mut cursor = Cursor::new(data);
        sink.copy_from(&mut cursor).unwrap();
        sink.commit(meta).unwrap();
    }

    #[test]
    fn stop_before_an_entry_returns_interrupted() {
        let dir = tempfile::tempdir().unwrap();
        let control = Arc::new(RunControl::new());
        control.stop();
        let mut sink = EntrySink::new(dir.path().join("out"), false, control);
        let error = sink.begin_file(&file_meta("a.txt", 1)).unwrap_err();
        assert!(matches!(error, SinkError::Interrupted));
    }

    #[test]
    fn pause_blocks_until_resume() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let control = Arc::new(RunControl::new());
        control.pause();
        let thread_control = Arc::clone(&control);
        let handle = std::thread::spawn(move || {
            let mut sink = EntrySink::new(root, false, thread_control);
            sink.begin_file(&file_meta("a.txt", 1))
        });
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!handle.is_finished());
        control.resume();
        let result = handle.join().unwrap().unwrap();
        assert_eq!(result, BeginFile::Write);
    }

    #[test]
    fn writes_file_inside_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        let meta = file_meta("a/b.txt", 5);
        write_entry(&mut sink, &meta, b"hello");
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_ok, 1);
        assert_eq!(fs::read(root.join("a/b.txt")).unwrap(), b"hello");
        assert!(!fs::read_dir(root.join("a")).unwrap().any(|entry| {
            entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".archive-extractor-")
        }));
    }

    #[test]
    fn resumes_matching_size_without_rewriting() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"original").unwrap();

        let mut sink = test_sink(&root, false);
        let meta = file_meta("a.txt", 8);
        assert_eq!(sink.begin_file(&meta).unwrap(), BeginFile::Resumed);
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_ok, 1);
        assert_eq!(summary.stats.entries_resumed, 1);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"original");
        assert!(!summary.root_created);
    }

    #[test]
    fn re_extracts_on_size_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"short").unwrap();

        let mut sink = test_sink(&root, false);
        write_entry(&mut sink, &file_meta("a.txt", 8), b"longer!!");
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_resumed, 0);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"longer!!");
    }

    #[test]
    fn overwrite_bypasses_resume() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.txt"), b"original").unwrap();

        let mut sink = test_sink(&root, true);
        write_entry(&mut sink, &file_meta("a.txt", 8), b"replaced");
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_resumed, 0);
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"replaced");
    }

    #[test]
    fn rejects_zip_slip_and_backslash_traversal() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);

        let meta = file_meta("../evil", 4);
        assert_eq!(sink.begin_file(&meta).unwrap(), BeginFile::Skipped);
        let meta = file_meta(r"a\..\..\evil", 4);
        assert_eq!(sink.begin_file(&meta).unwrap(), BeginFile::Skipped);
        let summary = sink.finish();
        assert_eq!(summary.stats.entries_skipped, 2);
        assert!(!dir.path().join("evil").exists());
    }

    #[test]
    fn rejects_absolute_and_drive_paths() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        assert_eq!(
            sink.begin_file(&file_meta("/tmp/evil", 1)).unwrap(),
            BeginFile::Skipped
        );
        assert_eq!(
            sink.begin_file(&file_meta(r"C:\evil", 1)).unwrap(),
            BeginFile::Skipped
        );
        assert_eq!(sink.finish().stats.entries_skipped, 2);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_intermediate_symlink() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let outside = dir.path().join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        symlink(&outside, root.join("link")).unwrap();

        let mut sink = test_sink(&root, false);
        let meta = file_meta("link/evil.txt", 4);
        assert_eq!(sink.begin_file(&meta).unwrap(), BeginFile::Skipped);
        assert!(!outside.join("evil.txt").exists());
        assert_eq!(sink.finish().skipped[0].reason, SkipReason::UnsafePath);
    }

    #[cfg(unix)]
    #[test]
    fn creates_in_root_symlink_and_rejects_escaping_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("target"), b"x").unwrap();
        let mut sink = test_sink(&root, false);

        let mut meta = file_meta("good-link", 0);
        meta.kind = EntryKind::Symlink;
        sink.add_symlink(&meta, Path::new("target")).unwrap();
        assert_eq!(
            fs::read_link(root.join("good-link")).unwrap(),
            PathBuf::from("target")
        );

        let mut bad = file_meta("bad-link", 0);
        bad.kind = EntryKind::Symlink;
        sink.add_symlink(&bad, Path::new("../../etc/passwd"))
            .unwrap();
        let summary = sink.finish();
        assert!(!root.join("bad-link").exists());
        assert_eq!(summary.stats.entries_ok, 1);
        assert_eq!(summary.stats.entries_skipped, 1);
        assert_eq!(summary.skipped[0].reason, SkipReason::UnsafePath);
    }

    #[test]
    fn failed_read_leaves_no_final_or_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        let meta = file_meta("a.bin", 100);
        assert_eq!(sink.begin_file(&meta).unwrap(), BeginFile::Write);
        sink.write_all(b"partial").unwrap();
        sink.fail_current(SkipReason::Crc, "CRC32 mismatch");
        let summary = sink.finish();

        assert!(!root.join("a.bin").exists());
        assert!(!root.exists());
        assert_eq!(summary.stats.entries_skipped, 1);
    }

    #[test]
    fn all_skipped_removes_created_empty_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        sink.ensure_root().unwrap();
        let meta = file_meta("../evil", 1);
        assert_eq!(sink.begin_file(&meta).unwrap(), BeginFile::Skipped);
        let summary = sink.finish();
        assert!(!root.exists());
        assert!(summary.root_created);
    }

    #[test]
    fn empty_archive_keeps_created_root() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        sink.ensure_root().unwrap();
        let summary = sink.finish();
        assert!(root.is_dir());
        assert_eq!(summary.stats.entries_ok, 0);
        assert_eq!(summary.stats.entries_skipped, 0);
    }

    #[test]
    fn rejects_symlinked_extraction_root() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir_all(&real).unwrap();
        let root = dir.path().join("out");
        symlink(&real, &root).unwrap();

        let mut sink = test_sink(&root, false);
        assert!(matches!(sink.ensure_root(), Err(SinkError::Archive(_))));
    }

    #[cfg(unix)]
    #[test]
    fn applies_mode_mtime_and_strips_special_bits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        let mtime = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
        let mut meta = file_meta("script.sh", 2);
        meta.mode = Some(0o4755);
        meta.mtime = Some(mtime);
        write_entry(&mut sink, &meta, b"#!");
        sink.finish();

        let path = root.join("script.sh");
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode, 0o755);
        let actual = fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(actual, mtime);
    }

    #[cfg(unix)]
    #[test]
    fn replaces_final_symlink_without_following_it() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        fs::create_dir_all(&root).unwrap();
        let outside = dir.path().join("outside.txt");
        fs::write(&outside, b"outside").unwrap();
        symlink(&outside, root.join("a.txt")).unwrap();

        let mut sink = test_sink(&root, false);
        write_entry(&mut sink, &file_meta("a.txt", 5), b"inner");
        sink.finish();
        assert_eq!(fs::read(root.join("a.txt")).unwrap(), b"inner");
        assert_eq!(fs::read(outside).unwrap(), b"outside");
    }

    #[cfg(unix)]
    #[test]
    fn preserves_non_utf8_names() {
        use std::os::unix::ffi::{OsStrExt, OsStringExt};
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("out");
        let mut sink = test_sink(&root, false);
        let raw = std::ffi::OsString::from_vec(b"bad\xffname".to_vec());
        let meta = file_meta(raw.to_str().unwrap_or("placeholder"), 2);
        // Build the entry path directly to keep the raw bytes.
        let mut meta = meta;
        meta.path = PathBuf::from(&raw);
        write_entry(&mut sink, &meta, b"ok");
        sink.finish();
        let stored = fs::read_dir(&root)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .file_name();
        assert_eq!(stored.as_bytes(), b"bad\xffname");
    }
}
