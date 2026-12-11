use std::collections::VecDeque;
use std::path::PathBuf;

use crate::cli::resolve_folder;
use crate::events::{ArchiveResult, ArchiveStarted, RunEvent, RunSummary, skip_summary};
use crate::model::{Candidate, Format, OutputKind, VerificationTier};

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
    pub input: PathBuf,
    pub jobs: usize,
    pub rows: Vec<ArchiveRow>,
    pub selected: usize,
    pub paused: bool,
    pub stopping: bool,
    pub finished: bool,
    pub quit: bool,
    pub help: bool,
    pub fatal: Option<String>,
    pub summary: Option<RunSummary>,
    pub issues: VecDeque<String>,
    pub total_candidates: usize,
    pub completed: usize,
    pub report_path: Option<PathBuf>,
    pub no_archives: bool,
    /// Root requested while a run is still stopping; applied when it finishes.
    pub pending_root: Option<PathBuf>,
    /// Open change-root prompt. While open it captures all key presses.
    pub root_prompt: Option<RootPrompt>,
}

#[derive(Debug, Default)]
pub struct RootPrompt {
    pub text: String,
    pub error: Option<String>,
}

impl App {
    pub fn new(input: PathBuf) -> Self {
        Self {
            input,
            jobs: 1,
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
            pending_root: None,
            root_prompt: None,
        }
    }

    pub fn handle_event(&mut self, event: &RunEvent) {
        match event {
            RunEvent::ScanWarning { path, message } => {
                self.push_issue(format!("warning: {}: {message}", path.display()));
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
            self.push_issue(format!(
                "{}: {}",
                result.display_name(),
                skip_summary(skipped)
            ));
        }
        for warning in &result.warnings {
            self.push_issue(format!("{}: {warning}", result.display_name()));
        }
        if let Some(error) = &result.error {
            self.push_issue(format!("{}: {error}", result.display_name()));
        }
        if let Some(error) = &result.delete_error {
            self.push_issue(format!("{}: delete failed: {error}", result.display_name()));
        }
    }

    fn push_issue(&mut self, issue: String) {
        self.issues.push_back(issue);
        while self.issues.len() > 200 {
            self.issues.pop_front();
        }
    }

    pub fn selected_row(&self) -> Option<&ArchiveRow> {
        self.rows.get(self.selected)
    }

    pub fn open_root_prompt(&mut self) {
        self.root_prompt = Some(RootPrompt::default());
    }

    pub fn close_root_prompt(&mut self) {
        self.root_prompt = None;
    }

    pub fn root_prompt_push(&mut self, character: char) {
        if let Some(prompt) = self.root_prompt.as_mut() {
            prompt.text.push(character);
            prompt.error = None;
        }
    }

    pub fn root_prompt_backspace(&mut self) {
        if let Some(prompt) = self.root_prompt.as_mut() {
            prompt.text.pop();
            prompt.error = None;
        }
    }

    pub fn root_prompt_clear(&mut self) {
        if let Some(prompt) = self.root_prompt.as_mut() {
            prompt.text.clear();
            prompt.error = None;
        }
    }

    /// Validate the typed folder. On success the prompt closes and the new
    /// canonical root is returned; on failure the prompt stays open with the
    /// reason shown below the input.
    pub fn submit_root_prompt(&mut self) -> Option<PathBuf> {
        let text = self.root_prompt.as_ref()?.text.trim().to_owned();
        if text.is_empty() {
            self.root_prompt = None;
            return None;
        }
        match resolve_folder(&expand_tilde(&text)) {
            Ok(path) => {
                self.root_prompt = None;
                Some(path)
            }
            Err(error) => {
                if let Some(prompt) = self.root_prompt.as_mut() {
                    prompt.error = Some(format!("{error:#}"));
                }
                None
            }
        }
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

/// Expand a leading `~` so typed folders behave like shell input.
fn expand_tilde(text: &str) -> PathBuf {
    if let Some(home) = home_dir() {
        if text == "~" {
            return home;
        }
        if let Some(rest) = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\")) {
            return home.join(rest);
        }
    }
    PathBuf::from(text)
}

fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}
