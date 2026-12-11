use std::path::PathBuf;
use std::time::Duration;

use time::OffsetDateTime;

use crate::extract::SinkStats;
use crate::model::{
    ArchiveStatus, Candidate, Format, OutputKind, SkipReason, SkippedEntry, VerificationTier,
};

/// One archive's complete result.
#[derive(Debug, Clone)]
pub struct ArchiveResult {
    pub index: usize,
    pub total: usize,
    pub source: PathBuf,
    pub output: PathBuf,
    pub output_kind: OutputKind,
    pub format: Format,
    pub status: ArchiveStatus,
    pub verification_tier: VerificationTier,
    pub verification_complete: bool,
    pub stats: SinkStats,
    pub skipped: Vec<SkippedEntry>,
    pub warnings: Vec<String>,
    pub error: Option<String>,
    pub source_deleted: bool,
    pub delete_error: Option<String>,
    pub started_at: OffsetDateTime,
    pub duration: Duration,
}

impl ArchiveResult {
    pub fn entries_total(&self) -> u64 {
        self.stats.total()
    }

    pub fn deletion_eligible(&self) -> bool {
        self.status == ArchiveStatus::Clean && self.verification_complete
    }

    pub fn display_name(&self) -> String {
        self.source
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.source.display().to_string())
    }
}

/// Events emitted by workers and consumed by the coordinator.
#[derive(Debug, Clone)]
pub enum RunEvent {
    ScanWarning {
        path: PathBuf,
        message: String,
    },
    ScanFinished {
        candidates: Vec<Candidate>,
    },
    ArchiveStarted(ArchiveStarted),
    ArchiveProgress {
        index: usize,
        stats: SinkStats,
        current: String,
    },
    ArchiveFinished(Box<ArchiveResult>),
    RunFinished(Box<RunSummary>),
    NoArchives,
    Fatal(String),
}

#[derive(Debug, Clone)]
pub struct ArchiveStarted {
    pub index: usize,
    pub total: usize,
    pub source: PathBuf,
    pub output: PathBuf,
    pub format: Format,
    pub output_kind: OutputKind,
}

/// Aggregated outcome of a whole run.
#[derive(Debug, Clone, Default)]
pub struct RunSummary {
    pub total_candidates: usize,
    pub started: usize,
    pub clean: usize,
    pub partial: usize,
    pub failed: usize,
    pub entries_total: u64,
    pub entries_ok: u64,
    pub entries_resumed: u64,
    pub entries_skipped: u64,
    pub sources_deleted: usize,
    pub sources_kept: usize,
    pub delete_failures: usize,
    pub interrupted: bool,
    pub fatal: Option<String>,
    pub not_started: usize,
    pub report_path: Option<PathBuf>,
    pub problems: Vec<String>,
    /// Total problems before `problems` was truncated for display.
    pub problems_total: usize,
}

impl RunSummary {
    pub fn build(
        total_candidates: usize,
        started: usize,
        results: &[ArchiveResult],
        interrupted: bool,
        report_path: Option<PathBuf>,
    ) -> Self {
        let mut summary = Self {
            total_candidates,
            started,
            interrupted,
            not_started: total_candidates.saturating_sub(started),
            report_path,
            ..Self::default()
        };

        for result in results {
            match result.status {
                ArchiveStatus::Clean => summary.clean += 1,
                ArchiveStatus::Partial => summary.partial += 1,
                ArchiveStatus::Failed => summary.failed += 1,
            }
            summary.entries_total += result.entries_total();
            summary.entries_ok += result.stats.entries_ok;
            summary.entries_resumed += result.stats.entries_resumed;
            summary.entries_skipped += result.stats.entries_skipped;
            if result.source_deleted {
                summary.sources_deleted += 1;
            } else {
                summary.sources_kept += 1;
            }
            if result.delete_error.is_some() {
                summary.delete_failures += 1;
            }
            if let Some(error) = &result.error {
                summary
                    .problems
                    .push(format!("{}: {error}", result.display_name()));
            }
            for skipped in &result.skipped {
                summary.problems.push(format!(
                    "{}: {} ({})",
                    result.display_name(),
                    skipped.path,
                    skipped.reason.label()
                ));
            }
            if let Some(error) = &result.delete_error {
                summary
                    .problems
                    .push(format!("{}: delete failed: {error}", result.display_name()));
            }
        }
        summary.problems_total = summary.problems.len();
        summary.problems.truncate(10);
        summary
    }

    pub fn has_issues(&self) -> bool {
        self.fatal.is_some()
            || self.interrupted
            || self.not_started > 0
            || self.partial > 0
            || self.failed > 0
            || self.delete_failures > 0
    }

    pub fn status_count_line(&self) -> String {
        format!(
            "{} archives: {} clean, {} partial, {} failed; {} sources deleted; {} kept",
            self.started,
            self.clean,
            self.partial,
            self.failed,
            self.sources_deleted,
            self.sources_kept
        )
    }
}

pub fn skip_summary(skipped: &SkippedEntry) -> String {
    let reason = match skipped.reason {
        SkipReason::Other => "other".to_string(),
        other => other.label().to_string(),
    };
    match &skipped.detail {
        Some(detail) => format!("{}: {reason} ({detail})", skipped.path),
        None => format!("{}: {reason}", skipped.path),
    }
}
