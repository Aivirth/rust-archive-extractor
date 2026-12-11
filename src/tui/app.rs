use std::collections::VecDeque;
use std::path::PathBuf;

use crate::cli::Config;
use crate::events::{ArchiveResult, ArchiveStarted, RunEvent, RunSummary, skip_summary};
use crate::model::{Candidate, Format, OutputKind, VerificationTier};
use crate::tui::file_picker::FilePicker;
use crate::tui::setup::SetupState;
use crate::tui::theme::AppTheme;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiStatus {
    #[default]
    Pending,
    Running,
    Ok,
    Unverified,
    Partial,
    Failed,
}

impl UiStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pending => "PENDING",
            Self::Running => "RUN",
            Self::Ok => "OK",
            Self::Unverified => "UNVERIFIED",
            Self::Partial => "PARTIAL",
            Self::Failed => "FAILED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueLevel {
    Note,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct Issue {
    pub level: IssueLevel,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AppMode {
    #[default]
    Setup,
    Dashboard,
}

#[derive(Debug, Clone)]
pub struct RunOptionsView {
    pub recursive: bool,
    pub overwrite: bool,
    pub delete_source: bool,
    pub jobs: usize,
    pub report: Option<PathBuf>,
}

impl RunOptionsView {
    fn from_config(config: &Config) -> Self {
        Self {
            recursive: config.recursive,
            overwrite: config.overwrite,
            delete_source: config.delete_source,
            jobs: config.jobs.get(),
            report: config.report.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArchiveRow {
    pub index: usize,
    pub name: String,
    pub source: PathBuf,
    pub output: PathBuf,
    pub format: Option<Format>,
    pub output_kind: Option<OutputKind>,
    pub status: UiStatus,
    pub ok: u64,
    pub resumed: u64,
    pub skipped: u64,
    pub total: Option<u64>,
    pub current: String,
    pub tier: Option<VerificationTier>,
    pub verification_complete: bool,
    pub error: Option<String>,
    pub source_deleted: bool,
    pub delete_error: Option<String>,
    pub warnings: Vec<String>,
    pub duration_ms: u64,
}

impl ArchiveRow {
    fn from_candidate(index: usize, candidate: &Candidate) -> Self {
        Self {
            index,
            name: candidate
                .source
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| candidate.source.display().to_string()),
            source: candidate.source.clone(),
            output: candidate.output.clone(),
            format: Some(candidate.format),
            output_kind: Some(candidate.output_kind),
            status: UiStatus::Pending,
            ok: 0,
            resumed: 0,
            skipped: 0,
            total: None,
            current: String::new(),
            tier: Some(candidate.tier()),
            verification_complete: false,
            error: None,
            source_deleted: false,
            delete_error: None,
            warnings: Vec::new(),
            duration_ms: 0,
        }
    }

    pub fn entries_label(&self) -> String {
        match (self.status, self.total) {
            (UiStatus::Running | UiStatus::Pending, _) => format!("{}", self.ok + self.skipped),
            (_, Some(total)) => format!("{}/{}", self.ok + self.skipped, total),
            _ => format!("{}", self.ok + self.skipped),
        }
    }
}

pub struct App {
    pub mode: AppMode,
    pub theme: AppTheme,
    pub setup: SetupState,
    pub picker: Option<FilePicker>,

    // Dashboard state for the current (or most recent) Run.
    pub input: PathBuf,
    pub jobs: usize,
    pub run_options: RunOptionsView,
    pub rows: Vec<ArchiveRow>,
    pub selected: usize,
    pub paused: bool,
    pub stopping: bool,
    pub finished: bool,
    pub quit: bool,
    pub help: bool,
    pub fatal: Option<String>,
    pub summary: Option<RunSummary>,
    pub issues: VecDeque<Issue>,
    pub total_candidates: usize,
    pub completed: usize,
    pub report_path: Option<PathBuf>,
    pub no_archives: bool,
}

impl App {
    pub fn new(config: &Config) -> Self {
        Self {
            mode: AppMode::Setup,
            theme: AppTheme::detect(),
            setup: SetupState::from_config(config),
            picker: None,
            input: config.input.clone(),
            jobs: config.jobs.get(),
            run_options: RunOptionsView::from_config(config),
            rows: Vec::new(),
            selected: 0,
            paused: false,
            stopping: false,
            finished: false,
            quit: false,
            help: false,
            fatal: None,
            summary: None,
            issues: VecDeque::new(),
            total_candidates: 0,
            completed: 0,
            report_path: None,
            no_archives: false,
        }
    }

    /// Enter the dashboard for a newly confirmed Run.
    pub fn begin_dashboard(&mut self, config: &Config) {
        self.mode = AppMode::Dashboard;
        self.picker = None;
        self.input = config.input.clone();
        self.jobs = config.jobs.get();
        self.run_options = RunOptionsView::from_config(config);
        self.rows.clear();
        self.selected = 0;
        self.paused = false;
        self.stopping = false;
        self.finished = false;
        self.help = false;
        self.fatal = None;
        self.summary = None;
        self.issues.clear();
        self.total_candidates = 0;
        self.completed = 0;
        self.report_path = None;
        self.no_archives = false;
        self.setup.waiting_for_stop = false;
        self.setup.pending_start = false;
    }

    /// Show the Setup screen without discarding the previous Run's state.
    pub fn open_setup(&mut self) {
        self.mode = AppMode::Setup;
        self.picker = None;
        self.help = false;
    }

    /// Return from Setup to the dashboard or its summary.
    pub fn return_to_dashboard(&mut self) {
        self.mode = AppMode::Dashboard;
        self.picker = None;
        self.help = false;
    }

    pub fn handle_event(&mut self, event: &RunEvent) {
        match event {
            RunEvent::ScanWarning { path, message } => {
                self.push_issue(
                    IssueLevel::Warning,
                    format!("scan: {}: {message}", path.display()),
                );
            }
            RunEvent::ScanFinished { candidates } => {
                self.total_candidates = candidates.len();
                self.rows = candidates
                    .iter()
                    .enumerate()
                    .map(|(index, candidate)| ArchiveRow::from_candidate(index + 1, candidate))
                    .collect();
            }
            RunEvent::ArchiveStarted(started) => self.archive_started(started),
            RunEvent::ArchiveProgress {
                index,
                stats,
                current,
            } => {
                if let Some(row) = self.rows.get_mut(index.saturating_sub(1)) {
                    row.ok = stats.entries_ok;
                    row.resumed = stats.entries_resumed;
                    row.skipped = stats.entries_skipped;
                    row.current = current.clone();
                    row.status = UiStatus::Running;
                }
            }
            RunEvent::ArchiveFinished(result) => self.archive_finished(result),
            RunEvent::RunFinished(summary) => {
                self.summary = Some((**summary).clone());
                self.report_path = summary.report_path.clone();
                self.finished = true;
            }
            RunEvent::NoArchives => {
                self.no_archives = true;
                self.finished = true;
            }
            RunEvent::Fatal(message) => {
                self.fatal = Some(message.clone());
                self.finished = true;
            }
        }
    }

    fn archive_started(&mut self, started: &ArchiveStarted) {
        let index = started.index.saturating_sub(1);
        while self.rows.len() <= index {
            let placeholder = ArchiveRow {
                index: self.rows.len() + 1,
                name: "…".to_string(),
                source: started.source.clone(),
                output: started.output.clone(),
                format: None,
                output_kind: None,
                status: UiStatus::Pending,
                ok: 0,
                resumed: 0,
                skipped: 0,
                total: None,
                current: String::new(),
                tier: None,
                verification_complete: false,
                error: None,
                source_deleted: false,
                delete_error: None,
                warnings: Vec::new(),
                duration_ms: 0,
            };
            self.rows.push(placeholder);
        }
        if let Some(row) = self.rows.get_mut(index) {
            row.status = UiStatus::Running;
            row.format = Some(started.format);
            row.output = started.output.clone();
            row.output_kind = Some(started.output_kind);
        }
    }

    fn archive_finished(&mut self, result: &ArchiveResult) {
        self.completed += 1;
        if let Some(row) = self.rows.get_mut(result.index.saturating_sub(1)) {
            row.status = match result.status {
                crate::model::ArchiveStatus::Clean => {
                    if result.verification_complete {
                        UiStatus::Ok
                    } else {
                        UiStatus::Unverified
                    }
                }
                crate::model::ArchiveStatus::Partial => {
                    if !result.verification_complete && result.stats.entries_skipped == 0 {
                        UiStatus::Unverified
                    } else {
                        UiStatus::Partial
                    }
                }
                crate::model::ArchiveStatus::Failed => UiStatus::Failed,
            };
            row.ok = result.stats.entries_ok;
            row.resumed = result.stats.entries_resumed;
            row.skipped = result.stats.entries_skipped;
            row.total = Some(result.entries_total());
            row.current.clear();
            row.tier = Some(result.verification_tier);
            row.verification_complete = result.verification_complete;
            row.error = result.error.clone();
            row.source_deleted = result.source_deleted;
            row.delete_error = result.delete_error.clone();
            row.warnings = result.warnings.clone();
            row.duration_ms = u64::try_from(result.duration.as_millis()).unwrap_or(u64::MAX);
        }
        for skipped in &result.skipped {
            self.push_issue(
                IssueLevel::Warning,
                format!("{}: {}", result.display_name(), skip_summary(skipped)),
            );
        }
        for warning in &result.warnings {
            self.push_issue(
                IssueLevel::Warning,
                format!("{}: {warning}", result.display_name()),
            );
        }
        if let Some(error) = &result.error {
            self.push_issue(
                IssueLevel::Error,
                format!("{}: {error}", result.display_name()),
            );
        }
        if let Some(error) = &result.delete_error {
            self.push_issue(
                IssueLevel::Error,
                format!("{}: delete failed: {error}", result.display_name()),
            );
        }
    }

    pub fn push_issue(&mut self, level: IssueLevel, text: String) {
        self.issues.push_back(Issue { level, text });
        while self.issues.len() > 200 {
            self.issues.pop_front();
        }
    }

    pub fn selected_row(&self) -> Option<&ArchiveRow> {
        self.rows.get(self.selected)
    }

    pub fn select_next(&mut self) {
        if !self.rows.is_empty() {
            self.selected = (self.selected + 1).min(self.rows.len() - 1);
        }
    }

    pub fn select_previous(&mut self) {
        self.selected = self.selected.saturating_sub(1);
    }

    pub fn select_next_page(&mut self) {
        if !self.rows.is_empty() {
            self.selected = (self.selected + 10).min(self.rows.len() - 1);
        }
    }

    pub fn select_previous_page(&mut self) {
        self.selected = self.selected.saturating_sub(10);
    }

    pub fn select_first(&mut self) {
        self.selected = 0;
    }

    pub fn select_last(&mut self) {
        self.selected = self.rows.len().saturating_sub(1);
    }

    pub fn progress_ratio(&self) -> f64 {
        if self.total_candidates == 0 {
            return 0.0;
        }
        self.completed as f64 / self.total_candidates as f64
    }

    pub fn status_counts(&self) -> (usize, usize, usize) {
        if let Some(summary) = &self.summary {
            return (summary.clean, summary.partial, summary.failed);
        }
        let mut clean = 0;
        let mut partial = 0;
        let mut failed = 0;
        for row in &self.rows {
            match row.status {
                UiStatus::Ok => clean += 1,
                UiStatus::Unverified | UiStatus::Partial => partial += 1,
                UiStatus::Failed => failed += 1,
                _ => {}
            }
        }
        (clean, partial, failed)
    }
}

#[cfg(test)]
pub fn test_config(input: PathBuf) -> Config {
    Config {
        input,
        recursive: false,
        overwrite: false,
        delete_source: false,
        jobs: std::num::NonZeroUsize::new(1).expect("one job"),
        no_tui: true,
        report: None,
        dry_run: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ArchiveStatus;
    use crate::tui::theme::AppTheme;
    use std::time::Duration;

    fn app() -> App {
        let mut app = App::new(&test_config(PathBuf::from("/in")));
        app.theme = AppTheme::color();
        app.mode = AppMode::Dashboard;
        app.handle_event(&RunEvent::ScanFinished {
            candidates: vec![
                Candidate {
                    source: PathBuf::from("/in/a.zip"),
                    format: Format::Zip,
                    output: PathBuf::from("/in/a"),
                    output_kind: OutputKind::Container,
                    plan_error: None,
                },
                Candidate {
                    source: PathBuf::from("/in/b.zip"),
                    format: Format::Zip,
                    output: PathBuf::from("/in/b"),
                    output_kind: OutputKind::Container,
                    plan_error: None,
                },
            ],
        });
        app
    }

    #[test]
    fn starts_on_the_setup_screen() {
        let app = App::new(&test_config(PathBuf::from("/in")));
        assert_eq!(app.mode, AppMode::Setup);
        assert!(app.rows.is_empty());
    }

    #[test]
    fn attaching_results_updates_rows_and_issues() {
        let mut app = app();
        app.handle_event(&RunEvent::ArchiveFinished(Box::new(ArchiveResult {
            index: 1,
            total: 2,
            source: PathBuf::from("/in/a.zip"),
            output: PathBuf::from("/in/a"),
            output_kind: OutputKind::Container,
            format: Format::Zip,
            status: ArchiveStatus::Partial,
            verification_tier: VerificationTier::PerEntry,
            verification_complete: true,
            stats: crate::extract::SinkStats {
                entries_ok: 1,
                entries_resumed: 0,
                entries_skipped: 1,
            },
            skipped: vec![crate::model::SkippedEntry::new(
                "bad.jpg",
                crate::model::SkipReason::Crc,
                "CRC32 mismatch",
            )],
            warnings: Vec::new(),
            error: None,
            source_deleted: false,
            delete_error: None,
            started_at: time::OffsetDateTime::now_utc(),
            duration: Duration::from_millis(25),
        })));
        assert_eq!(app.rows[0].status, UiStatus::Partial);
        assert_eq!(app.rows[0].skipped, 1);
        assert_eq!(app.issues.len(), 1);
        assert_eq!(app.issues[0].level, IssueLevel::Warning);
    }

    #[test]
    fn summary_sets_counts_and_finishes() {
        let mut app = app();
        app.handle_event(&RunEvent::RunFinished(Box::new(RunSummary {
            total_candidates: 2,
            started: 2,
            clean: 1,
            partial: 1,
            failed: 0,
            ..RunSummary::default()
        })));
        assert!(app.finished);
        assert_eq!(app.status_counts(), (1, 1, 0));
    }

    #[test]
    fn reopening_setup_keeps_the_summary() {
        let mut app = app();
        app.handle_event(&RunEvent::NoArchives);
        app.open_setup();
        assert_eq!(app.mode, AppMode::Setup);
        assert!(app.finished);
        app.return_to_dashboard();
        assert_eq!(app.mode, AppMode::Dashboard);
    }
}
