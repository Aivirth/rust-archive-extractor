use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use time::format_description::well_known::Rfc3339;

use crate::events::ArchiveResult;
use crate::model::{ArchiveStatus, Format, SkippedEntry, VerificationTier};

/// One JSONL record, matching spec §16.
#[derive(Debug, Serialize)]
struct ReportRecord<'a> {
    archive: String,
    output: String,
    format: Format,
    status: ArchiveStatus,
    verification_tier: VerificationTier,
    verification_complete: bool,
    entries_total: u64,
    entries_ok: u64,
    entries_resumed: u64,
    entries_skipped: u64,
    skipped: &'a [SkippedEntry],
    source_deleted: bool,
    delete_error: Option<&'a str>,
    error: Option<&'a str>,
    started_at: String,
    duration_ms: u64,
}

/// Writes one compact JSON object per finished archive, flushing each record.
pub struct ReportWriter {
    path: PathBuf,
    file: BufWriter<File>,
}

impl ReportWriter {
    pub fn create(path: &Path) -> Result<Self> {
        let resolved = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .context("cannot resolve the current directory for the report path")?
                .join(path)
        };
        if let Some(parent) = resolved.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create report directory {}", parent.display()))?;
        }
        let file = File::create(&resolved)
            .with_context(|| format!("cannot create report file {}", resolved.display()))?;
        Ok(Self {
            path: resolved,
            file: BufWriter::new(file),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write(&mut self, result: &ArchiveResult) -> Result<()> {
        let started_at = result
            .started_at
            .format(&Rfc3339)
            .context("cannot format report timestamp")?;
        let duration_ms = u64::try_from(result.duration.as_millis()).unwrap_or(u64::MAX);
        let record = ReportRecord {
            archive: result.source.to_string_lossy().into_owned(),
            output: result.output.to_string_lossy().into_owned(),
            format: result.format,
            status: result.status,
            verification_tier: result.verification_tier,
            verification_complete: result.verification_complete,
            entries_total: result.entries_total(),
            entries_ok: result.stats.entries_ok,
            entries_resumed: result.stats.entries_resumed,
            entries_skipped: result.stats.entries_skipped,
            skipped: &result.skipped,
            source_deleted: result.source_deleted,
            delete_error: result.delete_error.as_deref(),
            error: result.error.as_deref(),
            started_at,
            duration_ms,
        };
        serde_json::to_writer(&mut self.file, &record)
            .with_context(|| format!("cannot write report file {}", self.path.display()))?;
        self.file
            .write_all(b"\n")
            .with_context(|| format!("cannot write report file {}", self.path.display()))?;
        self.file
            .flush()
            .with_context(|| format!("cannot flush report file {}", self.path.display()))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::SinkStats;
    use crate::model::{OutputKind, SkipReason};
    use serde_json::Value;
    use time::OffsetDateTime;

    fn result() -> ArchiveResult {
        ArchiveResult {
            index: 1,
            total: 2,
            source: PathBuf::from("/tmp/photos.zip"),
            output: PathBuf::from("/tmp/photos"),
            output_kind: OutputKind::Container,
            format: Format::Zip,
            status: ArchiveStatus::Partial,
            verification_tier: VerificationTier::PerEntry,
            verification_complete: true,
            stats: SinkStats {
                entries_ok: 117,
                entries_resumed: 2,
                entries_skipped: 3,
            },
            skipped: vec![SkippedEntry::new(
                "img/0007.jpg",
                SkipReason::Crc,
                "CRC32 mismatch",
            )],
            warnings: Vec::new(),
            error: None,
            source_deleted: false,
            delete_error: None,
            started_at: OffsetDateTime::from_unix_timestamp(1_781_000_000).unwrap(),
            duration: std::time::Duration::from_millis(1234),
        }
    }

    #[test]
    fn writes_one_valid_json_object_per_record() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/report.jsonl");
        let mut writer = ReportWriter::create(&path).unwrap();
        writer.write(&result()).unwrap();
        writer.write(&result()).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        for line in lines {
            let value: Value = serde_json::from_str(line).unwrap();
            assert_eq!(value["archive"], "/tmp/photos.zip");
            assert_eq!(value["output"], "/tmp/photos");
            assert_eq!(value["format"], "zip");
            assert_eq!(value["status"], "partial");
            assert_eq!(value["verification_tier"], "per-entry");
            assert_eq!(value["verification_complete"], true);
            assert_eq!(value["entries_total"], 120);
            assert_eq!(value["entries_ok"], 117);
            assert_eq!(value["entries_resumed"], 2);
            assert_eq!(value["entries_skipped"], 3);
            assert_eq!(value["skipped"][0]["reason"], "crc");
            assert_eq!(value["skipped"][0]["detail"], "CRC32 mismatch");
            assert_eq!(value["source_deleted"], false);
            assert!(value["delete_error"].is_null());
            assert!(value["error"].is_null());
            let timestamp = value["started_at"].as_str().unwrap();
            assert!(OffsetDateTime::parse(timestamp, &Rfc3339).is_ok());
            assert_eq!(value["duration_ms"], 1234);
        }
    }

    #[test]
    fn create_truncates_an_existing_report() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report.jsonl");
        std::fs::write(&path, "old contents\n").unwrap();
        let _writer = ReportWriter::create(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "");
    }

    #[test]
    fn create_fails_when_parent_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("file");
        std::fs::write(&parent, b"x").unwrap();
        assert!(ReportWriter::create(&parent.join("report.jsonl")).is_err());
    }
}
