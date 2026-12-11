use std::path::Path;

use crate::engine::RunObserver;
use crate::events::{ArchiveResult, ArchiveStarted, RunEvent, RunSummary, skip_summary};
use crate::model::OutputKind;

/// Line-oriented output used by `--no-tui`, non-TTY runs, and dry runs.
pub struct Headless;

/// Observer that writes the line-oriented format.
pub struct HeadlessObserver;

impl RunObserver for HeadlessObserver {
    fn event(&mut self, event: &RunEvent) {
        match event {
            RunEvent::ScanWarning { path, message } => Headless::scan_warning(path, message),
            RunEvent::ArchiveStarted(started) => Headless::archive_started(started),
            RunEvent::ArchiveFinished(result) => Headless::archive_finished(result),
            RunEvent::Fatal(message) => eprintln!("archive-extractor: fatal: {message}"),
            RunEvent::ArchiveProgress { .. }
            | RunEvent::ScanFinished { .. }
            | RunEvent::RunFinished(_)
            | RunEvent::NoArchives => {}
        }
    }

    fn summary(&mut self, summary: &RunSummary) {
        Headless::summary(summary);
    }

    fn no_archives(&mut self) {
        println!("No archives found");
    }
}

impl Headless {
    pub fn scan_warning(path: &Path, message: &str) {
        eprintln!("  warning: {}: {message}", path.display());
    }

    pub fn archive_started(started: &ArchiveStarted) {
        let output = match started.output_kind {
            OutputKind::Container => format!("{}/", started.output.display()),
            OutputKind::SingleFile => started.output.display().to_string(),
        };
        println!(
            "[{:>2}/{}] {} ({}) -> {}",
            started.index,
            started.total,
            display_name(&started.source),
            started.format.label(),
            output
        );
    }

    pub fn archive_finished(result: &ArchiveResult) {
        for warning in &result.warnings {
            eprintln!("  warning: {}: {warning}", result.display_name());
        }
        for skipped in &result.skipped {
            eprintln!("  skip {}", skip_summary(skipped));
        }
        println!(
            "[{:>2}/{}] {}: {} ({} ok, {} skipped, {} resumed)",
            result.index,
            result.total,
            result.display_name(),
            result.status.label(),
            result.stats.entries_ok,
            result.stats.entries_skipped,
            result.stats.entries_resumed
        );
        if result.source_deleted {
            println!("  deleted source {}", result.source.display());
        }
        if let Some(error) = &result.delete_error {
            eprintln!("  delete failed for {}: {error}", result.source.display());
        }
        if let Some(error) = &result.error {
            eprintln!("  error: {}: {error}", result.display_name());
        }
    }

    pub fn summary(summary: &RunSummary) {
        let mut line = summary.status_count_line();
        if summary.interrupted {
            line.push_str("; interrupted");
        }
        if summary.not_started > 0 {
            line.push_str(&format!("; {} not started", summary.not_started));
        }
        println!("{line}");
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
