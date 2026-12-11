use std::collections::VecDeque;
use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use crossbeam_channel::{Sender, unbounded};
use time::OffsetDateTime;

use crate::RunOutcome;
use crate::cli::Config;
use crate::events::{ArchiveResult, ArchiveStarted, RunEvent, RunSummary};
use crate::extract::sink::SinkSummary;
use crate::extract::{BackendReport, EntrySink, RunControl, SinkError, display_path};
use crate::headless::HeadlessObserver;
use crate::model::{ArchiveStatus, Candidate, Format};
use crate::report::ReportWriter;
use crate::scan;

static SIGNAL_CONTROL: OnceLock<Mutex<Weak<RunControl>>> = OnceLock::new();

/// Receives run events from the coordinator. Headless output and the TUI both
/// implement this.
pub trait RunObserver {
    fn event(&mut self, event: &RunEvent);
    fn summary(&mut self, summary: &RunSummary);
    fn no_archives(&mut self) {}
}

/// Run a full scan, extraction, reporting, and summary cycle.
pub fn run(config: &Config) -> Result<RunOutcome> {
    let control = Arc::new(RunControl::new());
    run_with_observer(config, control, &mut HeadlessObserver)
}

/// Run with an externally owned control handle and observer.
///
/// Headless execution scans and extracts in one call. The TUI does not use
/// this path: it scans for the Setup screen preview and then calls
/// [`extract_scanned`] with the exact candidate set the user confirmed.
pub fn run_with_observer(
    config: &Config,
    control: Arc<RunControl>,
    observer: &mut dyn RunObserver,
) -> Result<RunOutcome> {
    if config.dry_run {
        return crate::dry_run::run(config);
    }

    let scanned = scan::scan(&config.input, config.recursive);
    extract_scanned(config, control, observer, scanned)
}

/// Extract an already scanned candidate set, reporting progress to `observer`.
///
/// The TUI calls this after the Setup screen has shown the user exactly which
/// archives will be processed. Scan warnings are replayed so the dashboard's
/// issues pane sees the same problems the preview showed.
pub fn extract_scanned(
    config: &Config,
    control: Arc<RunControl>,
    observer: &mut dyn RunObserver,
    scanned: scan::ScanOutcome,
) -> Result<RunOutcome> {
    let scan::ScanOutcome {
        candidates,
        warnings,
    } = scanned;

    let mut report = match &config.report {
        Some(path) => Some(ReportWriter::create(path)?),
        None => None,
    };
    let report_path = report.as_ref().map(|writer| writer.path().to_path_buf());

    for warning in &warnings {
        observer.event(&RunEvent::ScanWarning {
            path: warning.path.clone(),
            message: warning.message.clone(),
        });
    }
    observer.event(&RunEvent::ScanFinished {
        candidates: candidates.clone(),
    });
    if candidates.is_empty() {
        observer.no_archives();
        return Ok(RunOutcome::Clean);
    }

    let total = candidates.len();
    install_signal_handler();
    publish_signal_control(&control);

    let queue = Arc::new(Mutex::new(
        candidates
            .into_iter()
            .enumerate()
            .map(|(index, candidate)| (index + 1, candidate))
            .collect::<VecDeque<_>>(),
    ));

    let (sender, receiver) = unbounded::<RunEvent>();
    let worker_count = config.jobs.get().min(total).max(1);
    let mut handles = Vec::with_capacity(worker_count);
    for _ in 0..worker_count {
        let queue = Arc::clone(&queue);
        let config = config.clone();
        let control = Arc::clone(&control);
        let sender = sender.clone();
        handles.push(std::thread::spawn(move || {
            worker(queue, config, control, sender, total);
        }));
    }
    drop(sender);

    let mut results = Vec::with_capacity(total);
    let mut fatal: Option<String> = None;
    for event in receiver {
        match &event {
            RunEvent::ArchiveFinished(result) => {
                if let Some(writer) = report.as_mut()
                    && let Err(error) = writer.write(result)
                {
                    let message = format!("report write failed: {error:#}");
                    fatal = Some(message.clone());
                    control.stop();
                    observer.event(&RunEvent::Fatal(message));
                }
            }
            RunEvent::Fatal(message) => {
                fatal = Some(message.clone());
                control.stop();
            }
            _ => {}
        }
        observer.event(&event);
        if let RunEvent::ArchiveFinished(result) = event {
            results.push(*result);
        }
    }

    for handle in handles {
        let _ = handle.join();
    }

    let interrupted = control.is_stopped() && fatal.is_none();
    let mut summary = RunSummary::build(total, results.len(), &results, interrupted, report_path);
    summary.fatal = fatal.clone();
    observer.summary(&summary);

    if let Some(fatal) = fatal {
        return Err(anyhow!(fatal));
    }
    Ok(if summary.has_issues() {
        RunOutcome::Issues
    } else {
        RunOutcome::Clean
    })
}

fn worker(
    queue: Arc<Mutex<VecDeque<(usize, Candidate)>>>,
    config: Config,
    control: Arc<RunControl>,
    sender: Sender<RunEvent>,
    total: usize,
) {
    loop {
        if control.is_stopped() {
            break;
        }
        let next = {
            let mut queue = queue.lock().expect("candidate queue poisoned");
            queue.pop_front()
        };
        let Some((index, candidate)) = next else {
            break;
        };

        let started = ArchiveStarted {
            index,
            total,
            source: candidate.source.clone(),
            output: candidate.output.clone(),
            format: candidate.format,
            output_kind: candidate.output_kind,
        };
        let _ = sender.send(RunEvent::ArchiveStarted(started));

        let outcome = catch_unwind(AssertUnwindSafe(|| {
            extract_one(index, total, &candidate, &config, &control, &sender)
        }));

        let result = match outcome {
            Ok(Ok(result)) => result,
            Ok(Err(fatal)) => {
                let _ = sender.send(RunEvent::Fatal(fatal));
                control.stop();
                break;
            }
            Err(payload) => {
                let message = panic_message(payload);
                failed_result(
                    index,
                    total,
                    &candidate,
                    format!("worker panicked: {message}"),
                )
            }
        };
        let _ = sender.send(RunEvent::ArchiveFinished(Box::new(result)));
    }
}

fn extract_one(
    index: usize,
    total: usize,
    candidate: &Candidate,
    config: &Config,
    control: &Arc<RunControl>,
    sender: &Sender<RunEvent>,
) -> Result<ArchiveResult, String> {
    let started_at = OffsetDateTime::now_utc();
    let started_instant = Instant::now();

    if let Some(error) = &candidate.plan_error {
        return Ok(result_from_parts(
            index,
            total,
            candidate,
            SinkSummary::default(),
            ArchiveStatus::Failed,
            false,
            Some(error.clone()),
            false,
            None,
            started_at,
            started_instant.elapsed(),
        ));
    }

    if !candidate.format.is_container() {
        let stream_report = match crate::extract::stream::extract(
            &candidate.source,
            candidate.format,
            &candidate.output,
            config.overwrite,
            control,
        ) {
            Ok(report) => report,
            Err(SinkError::StorageFull) => return Err("storage full".to_string()),
            Err(SinkError::Interrupted) => {
                return Ok(failed_result(
                    index,
                    total,
                    candidate,
                    "interrupted".to_string(),
                ));
            }
            Err(SinkError::Archive(message)) => {
                return Ok(failed_result(index, total, candidate, message));
            }
        };
        if stream_report.interrupted {
            return Ok(result_from_parts(
                index,
                total,
                candidate,
                stream_report.summary,
                ArchiveStatus::Partial,
                false,
                Some("interrupted".to_string()),
                false,
                None,
                started_at,
                started_instant.elapsed(),
            ));
        }
        let status = classify(
            &stream_report.summary,
            Some(&BackendReport {
                verification_complete: stream_report.verification_complete,
                error: stream_report.error.clone(),
            }),
        );
        let (source_deleted, delete_error) = maybe_delete_source(
            config,
            candidate,
            status,
            stream_report.verification_complete,
        );
        return Ok(result_from_parts(
            index,
            total,
            candidate,
            stream_report.summary,
            status,
            stream_report.verification_complete,
            stream_report.error,
            source_deleted,
            delete_error,
            started_at,
            started_instant.elapsed(),
        ));
    }

    let mut sink = EntrySink::new(
        candidate.output.clone(),
        config.overwrite,
        Arc::clone(control),
    );
    {
        let sender = sender.clone();
        sink.set_progress(Box::new(move |stats, path| {
            let _ = sender.send(RunEvent::ArchiveProgress {
                index,
                stats,
                current: display_path(path),
            });
        }));
    }

    let backend_result = match candidate.format {
        Format::Zip => crate::extract::zip::extract(&candidate.source, &mut sink),
        Format::SevenZ => crate::extract::sevenz::extract(&candidate.source, &mut sink),
        Format::Rar => extract_rar(&candidate.source, &mut sink),
        Format::Tar | Format::TarGz | Format::TarBz2 | Format::TarXz | Format::TarZst => {
            crate::extract::tar::extract(&candidate.source, candidate.format, &mut sink)
        }
        _ => unreachable!("filtered above"),
    };

    let outcome = match backend_result {
        Ok(report) => Extraction::Done {
            summary: sink.finish(),
            report,
        },
        Err(SinkError::Interrupted) => Extraction::Interrupted {
            summary: sink.finish(),
        },
        Err(SinkError::StorageFull) => return Err("storage full".to_string()),
        Err(SinkError::Archive(message)) => Extraction::Failed {
            summary: sink.finish(),
            error: message,
        },
    };

    let (summary, status, verification_complete, error) = match outcome {
        Extraction::Done { summary, report } => {
            let status = classify(&summary, Some(&report));
            (summary, status, report.verification_complete, report.error)
        }
        Extraction::Interrupted { summary } => (
            summary,
            ArchiveStatus::Partial,
            false,
            Some("interrupted".to_string()),
        ),
        Extraction::Failed { summary, error } => {
            (summary, ArchiveStatus::Failed, false, Some(error))
        }
    };

    let (source_deleted, delete_error) =
        maybe_delete_source(config, candidate, status, verification_complete);

    Ok(result_from_parts(
        index,
        total,
        candidate,
        summary,
        status,
        verification_complete,
        error,
        source_deleted,
        delete_error,
        started_at,
        started_instant.elapsed(),
    ))
}

enum Extraction {
    Done {
        summary: SinkSummary,
        report: BackendReport,
    },
    Interrupted {
        summary: SinkSummary,
    },
    Failed {
        summary: SinkSummary,
        error: String,
    },
}

fn extract_rar(source: &std::path::Path, sink: &mut EntrySink) -> Result<BackendReport, SinkError> {
    #[cfg(feature = "rar")]
    {
        crate::extract::rar::extract(source, sink)
    }
    #[cfg(not(feature = "rar"))]
    {
        let _ = (source, sink);
        Ok(BackendReport {
            verification_complete: false,
            error: Some("RAR support was not compiled in (feature `rar` is disabled)".to_string()),
        })
    }
}

fn maybe_delete_source(
    config: &Config,
    candidate: &Candidate,
    status: ArchiveStatus,
    verification_complete: bool,
) -> (bool, Option<String>) {
    if config.delete_source && status == ArchiveStatus::Clean && verification_complete {
        match fs::remove_file(&candidate.source) {
            Ok(()) => (true, None),
            Err(error) => (
                false,
                Some(format!(
                    "cannot delete {}: {error}",
                    candidate.source.display()
                )),
            ),
        }
    } else {
        (false, None)
    }
}

fn classify(summary: &SinkSummary, report: Option<&BackendReport>) -> ArchiveStatus {
    let error = report.and_then(|report| report.error.as_ref());
    let verification_complete = report.is_some_and(|report| report.verification_complete);
    if summary.stats.entries_ok == 0 && (error.is_some() || summary.stats.entries_skipped > 0) {
        return ArchiveStatus::Failed;
    }
    if error.is_some() || summary.stats.entries_skipped > 0 || !verification_complete {
        return ArchiveStatus::Partial;
    }
    ArchiveStatus::Clean
}

#[allow(clippy::too_many_arguments)]
fn result_from_parts(
    index: usize,
    total: usize,
    candidate: &Candidate,
    summary: SinkSummary,
    status: ArchiveStatus,
    verification_complete: bool,
    error: Option<String>,
    source_deleted: bool,
    delete_error: Option<String>,
    started_at: OffsetDateTime,
    duration: Duration,
) -> ArchiveResult {
    ArchiveResult {
        index,
        total,
        source: candidate.source.clone(),
        output: candidate.output.clone(),
        output_kind: candidate.output_kind,
        format: candidate.format,
        status,
        verification_tier: candidate.tier(),
        verification_complete,
        stats: summary.stats,
        skipped: summary.skipped,
        warnings: summary.warnings,
        error,
        source_deleted,
        delete_error,
        started_at,
        duration,
    }
}

fn failed_result(
    index: usize,
    total: usize,
    candidate: &Candidate,
    error: String,
) -> ArchiveResult {
    result_from_parts(
        index,
        total,
        candidate,
        SinkSummary::default(),
        ArchiveStatus::Failed,
        false,
        Some(error),
        false,
        None,
        OffsetDateTime::now_utc(),
        Duration::ZERO,
    )
}

fn panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic payload".to_string()
    }
}

fn install_signal_handler() {
    let _ = ctrlc::set_handler(|| {
        if let Some(control) = SIGNAL_CONTROL
            .get()
            .and_then(|slot| slot.lock().ok())
            .and_then(|slot| slot.upgrade())
        {
            control.stop();
        }
    });
}

fn publish_signal_control(control: &Arc<RunControl>) {
    let slot = SIGNAL_CONTROL.get_or_init(|| Mutex::new(Weak::new()));
    if let Ok(mut slot) = slot.lock() {
        *slot = Arc::downgrade(control);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::extract::SinkStats;
    use crate::model::{OutputKind, VerificationTier};
    use std::path::PathBuf;

    fn summary(ok: u64, skipped: u64) -> SinkSummary {
        SinkSummary {
            stats: SinkStats {
                entries_ok: ok,
                entries_resumed: 0,
                entries_skipped: skipped,
            },
            ..SinkSummary::default()
        }
    }

    fn report(complete: bool, error: Option<&str>) -> BackendReport {
        BackendReport {
            verification_complete: complete,
            error: error.map(str::to_string),
        }
    }

    #[test]
    fn classifies_clean_partial_and_failed() {
        assert_eq!(
            classify(&summary(2, 0), Some(&report(true, None))),
            ArchiveStatus::Clean
        );
        assert_eq!(
            classify(&summary(2, 1), Some(&report(true, None))),
            ArchiveStatus::Partial
        );
        assert_eq!(
            classify(&summary(0, 2), Some(&report(true, None))),
            ArchiveStatus::Failed
        );
        assert_eq!(
            classify(&summary(2, 0), Some(&report(false, None))),
            ArchiveStatus::Partial
        );
        assert_eq!(
            classify(&summary(0, 0), Some(&report(false, Some("bad")))),
            ArchiveStatus::Failed
        );
        assert_eq!(
            classify(&summary(0, 0), Some(&report(true, None))),
            ArchiveStatus::Clean
        );
    }

    #[allow(dead_code)]
    fn candidate() -> Candidate {
        Candidate {
            source: PathBuf::from("/tmp/a.zip"),
            format: Format::Zip,
            output: PathBuf::from("/tmp/a"),
            output_kind: OutputKind::Container,
            plan_error: None,
        }
    }

    #[allow(dead_code)]
    fn tier() -> VerificationTier {
        VerificationTier::PerEntry
    }
}
