use std::path::PathBuf;
use std::time::SystemTime;

use serde::{Deserialize, Serialize};

/// A supported archive container or compression scheme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Format {
    #[serde(rename = "zip")]
    Zip,
    #[serde(rename = "7z")]
    SevenZ,
    #[serde(rename = "rar")]
    Rar,
    #[serde(rename = "tar")]
    Tar,
    #[serde(rename = "tar.gz")]
    TarGz,
    #[serde(rename = "tar.bz2")]
    TarBz2,
    #[serde(rename = "tar.xz")]
    TarXz,
    #[serde(rename = "tar.zst")]
    TarZst,
    #[serde(rename = "gzip")]
    Gzip,
    #[serde(rename = "bzip2")]
    Bzip2,
    #[serde(rename = "xz")]
    Xz,
    #[serde(rename = "zstd")]
    Zstd,
}

impl Format {
    /// Stable lowercase label used in output and reports.
    pub fn label(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::SevenZ => "7z",
            Self::Rar => "rar",
            Self::Tar => "tar",
            Self::TarGz => "tar.gz",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::TarZst => "tar.zst",
            Self::Gzip => "gzip",
            Self::Bzip2 => "bzip2",
            Self::Xz => "xz",
            Self::Zstd => "zstd",
        }
    }

    pub fn is_container(self) -> bool {
        !matches!(self, Self::Gzip | Self::Bzip2 | Self::Xz | Self::Zstd)
    }

    pub fn tier(self) -> VerificationTier {
        match self {
            Self::Zip | Self::SevenZ | Self::Rar => VerificationTier::PerEntry,
            Self::Tar => VerificationTier::HeaderOnly,
            Self::TarGz | Self::TarBz2 | Self::TarXz | Self::TarZst => VerificationTier::PerStream,
            Self::Gzip | Self::Bzip2 | Self::Xz | Self::Zstd => VerificationTier::PerStream,
        }
    }
}

/// How strongly an archive's contents can be verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VerificationTier {
    #[serde(rename = "per-entry")]
    PerEntry,
    #[serde(rename = "per-stream")]
    PerStream,
    #[serde(rename = "header-only")]
    HeaderOnly,
    #[serde(rename = "none")]
    None,
}

impl VerificationTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::PerEntry => "per-entry",
            Self::PerStream => "per-stream",
            Self::HeaderOnly => "header-only",
            Self::None => "none",
        }
    }
}

/// Final status of one archive in a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveStatus {
    Clean,
    Partial,
    Failed,
}

impl ArchiveStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Clean => "clean",
            Self::Partial => "partial",
            Self::Failed => "failed",
        }
    }
}

/// Why one entry of an archive was not written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SkipReason {
    #[serde(rename = "crc")]
    Crc,
    #[serde(rename = "encrypted")]
    Encrypted,
    #[serde(rename = "unsupported")]
    Unsupported,
    #[serde(rename = "unsafe-path")]
    UnsafePath,
    #[serde(rename = "conflict")]
    Conflict,
    #[serde(rename = "io")]
    Io,
    #[serde(rename = "other")]
    Other,
}

impl SkipReason {
    pub fn label(self) -> &'static str {
        match self {
            Self::Crc => "crc",
            Self::Encrypted => "encrypted",
            Self::Unsupported => "unsupported",
            Self::UnsafePath => "unsafe-path",
            Self::Conflict => "conflict",
            Self::Io => "io",
            Self::Other => "other",
        }
    }
}

/// A skipped entry as reported to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkippedEntry {
    pub path: String,
    pub reason: SkipReason,
    pub detail: Option<String>,
}

impl SkippedEntry {
    pub fn new(path: impl Into<String>, reason: SkipReason, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Self {
            path: path.into(),
            reason,
            detail: (!detail.is_empty()).then_some(detail),
        }
    }
}

/// The kind of one archive entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Directory,
    Symlink,
    Special,
}

/// Metadata for one entry, before path sanitization.
#[derive(Debug, Clone)]
pub struct EntryMeta {
    /// Archive-relative path exactly as recorded in the archive.
    pub path: PathBuf,
    pub kind: EntryKind,
    /// Declared uncompressed size, when the format declares one.
    pub size: Option<u64>,
    pub mode: Option<u32>,
    pub mtime: Option<SystemTime>,
    pub has_checksum: bool,
}

impl EntryMeta {
    pub fn file(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            kind: EntryKind::File,
            size: None,
            mode: None,
            mtime: None,
            has_checksum: false,
        }
    }
}

/// Where an archive writes its result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputKind {
    /// A directory beside the source.
    Container,
    /// A single file beside the source.
    SingleFile,
}

/// One discovered archive with its resolved output plan.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub source: PathBuf,
    pub format: Format,
    pub output: PathBuf,
    pub output_kind: OutputKind,
    /// Set when the output plan itself cannot be satisfied (for example an
    /// unresolvable collision). The archive is reported failed without opening.
    pub plan_error: Option<String>,
}

impl Candidate {
    pub fn tier(&self) -> VerificationTier {
        self.format.tier()
    }

    pub fn output_kind(&self) -> OutputKind {
        match self.format.is_container() {
            true => OutputKind::Container,
            false => OutputKind::SingleFile,
        }
    }
}
