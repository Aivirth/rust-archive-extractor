use std::collections::HashMap;
use std::fs;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_interact::components::{CheckBoxState, InputState};
use ratatui_interact::state::FocusManager;
use ratatui_interact::traits::ClickRegionRegistry;

use crate::cli::{self, Config, default_jobs};
use crate::model::Format;
use crate::scan::{ScanOutcome, ScanWarning};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SetupField {
    InputFolder,
    Browse,
    Recursive,
    Overwrite,
    DeleteSource,
    Jobs,
    Report,
    Scan,
    Start,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageLevel {
    Info,
    Warning,
    Error,
}

#[derive(Debug, Clone)]
pub struct SetupMessage {
    pub level: MessageLevel,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct ScanRequest {
    pub generation: u64,
    pub input_text: String,
    pub recursive: bool,
}

#[derive(Debug)]
pub struct ScanMessage {
    pub generation: u64,
    pub input_text: String,
    pub recursive: bool,
    pub result: Result<(PathBuf, ScanOutcome), String>,
}

#[derive(Debug)]
pub struct ScanPreview {
    pub input_text: String,
    pub recursive: bool,
    pub input: PathBuf,
    pub outcome: ScanOutcome,
}

impl ScanPreview {
    pub fn is_empty(&self) -> bool {
        self.outcome.candidates.is_empty()
    }

    pub fn warning_count(&self) -> usize {
        self.outcome.warnings.len()
    }

    pub fn first_warning(&self) -> Option<&ScanWarning> {
        self.outcome.warnings.first()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupAction {
    None,
    Scan,
    Start,
    Quit,
    OpenPicker,
    Back,
}

#[derive(Debug)]
pub enum StartDecision {
    None,
    Wait,
    Scan(ScanRequest),
    Start(Config, ScanOutcome),
}

pub struct SetupState {
    pub input: InputState,
    pub report: InputState,
    pub jobs: InputState,
    pub recursive: CheckBoxState,
    pub overwrite: CheckBoxState,
    pub delete_source: CheckBoxState,
    pub focus: FocusManager<SetupField>,
    pub clicks: ClickRegionRegistry<SetupField>,
    pub preview: Option<ScanPreview>,
    pub scanning: bool,
    pub pending_start: bool,
    pub message: Option<SetupMessage>,
    pub report_abs: Option<PathBuf>,
    pub report_exists: bool,
    pub report_is_dir: bool,
    pub waiting_for_stop: bool,
    pub tick: u64,
    cwd: PathBuf,
    generation: u64,
    last_input: String,
    last_recursive: bool,
    last_jobs: String,
    last_report: String,
    last_checkboxes: (bool, bool),
}

impl SetupState {
    pub fn from_config(config: &Config) -> Self {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let report = config
            .report
            .as_ref()
            .map(|path| {
                let expanded = cli::expand_tilde(&path.to_string_lossy());
                display_absolute(&expanded, &cwd)
            })
            .unwrap_or_default();
        let jobs = config.jobs.get().to_string();
        let input = config.input.display().to_string();
        let mut focus = FocusManager::new();
        focus.register_all([
            SetupField::InputFolder,
            SetupField::Browse,
            SetupField::Recursive,
            SetupField::Overwrite,
            SetupField::DeleteSource,
            SetupField::Jobs,
            SetupField::Report,
            SetupField::Scan,
            SetupField::Start,
            SetupField::Quit,
        ]);
        let mut state = Self {
            input: InputState::new(input.clone()),
            report: InputState::new(report.clone()),
            jobs: InputState::new(jobs.clone()),
            recursive: CheckBoxState::new(config.recursive),
            overwrite: CheckBoxState::new(config.overwrite),
            delete_source: CheckBoxState::new(config.delete_source),
            focus,
            clicks: ClickRegionRegistry::new(),
            preview: None,
            scanning: false,
            pending_start: false,
            message: None,
            report_abs: None,
            report_exists: false,
            report_is_dir: false,
            waiting_for_stop: false,
            tick: 0,
            cwd,
            generation: 0,
            last_input: input.trim().to_owned(),
            last_recursive: config.recursive,
            last_jobs: jobs,
            last_report: report,
            last_checkboxes: (config.overwrite, config.delete_source),
        };
        state.refresh_report_hint();
        state.refresh_focus();
        state
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_typing(&self) -> bool {
        matches!(
            self.focus.current(),
            Some(SetupField::InputFolder | SetupField::Jobs | SetupField::Report)
        )
    }

    pub fn focused(&self) -> Option<SetupField> {
        self.focus.current().copied()
    }

    pub fn can_scan(&self) -> bool {
        !self.waiting_for_stop && !self.scanning
    }

    pub fn scan_label(&self) -> &'static str {
        if self.scanning { "Scanning…" } else { "Scan" }
    }

    pub fn start_label(&self) -> &'static str {
        if self.pending_start {
            "Starting…"
        } else {
            "Start"
        }
    }

    pub fn spinner(&self) -> &'static str {
        const FRAMES: [&str; 4] = ["⠋", "⠙", "⠹", "⠸"];
        FRAMES[(self.tick as usize / 2) % FRAMES.len()]
    }

    /// Recompute focus flags, report hints, and preview freshness.
    ///
    /// Called once per event-loop iteration so edits made by keys, mouse, or
    /// the folder picker all share the same invalidation rules.
    pub fn sync(&mut self) {
        let input = self.input.text.trim().to_owned();
        let recursive = self.recursive.checked;
        let jobs = self.jobs.text.clone();
        let report = self.report.text.clone();
        let checkboxes = (self.overwrite.checked, self.delete_source.checked);

        let scan_changed = input != self.last_input || recursive != self.last_recursive;
        let any_changed = scan_changed
            || jobs != self.last_jobs
            || report != self.last_report
            || checkboxes != self.last_checkboxes;

        if scan_changed {
            self.invalidate_scan();
        }
        if any_changed {
            self.message = None;
        }
        if report != self.last_report {
            self.refresh_report_hint();
        }

        self.last_input = input;
        self.last_recursive = recursive;
        self.last_jobs = jobs;
        self.last_report = report;
        self.last_checkboxes = checkboxes;
        self.refresh_focus();
    }

    fn refresh_focus(&mut self) {
        let focused = self.focus.current().copied();
        self.input.focused = focused == Some(SetupField::InputFolder);
        self.report.focused = focused == Some(SetupField::Report);
        self.jobs.focused = focused == Some(SetupField::Jobs);
        self.recursive
            .set_focused(focused == Some(SetupField::Recursive));
        self.overwrite
            .set_focused(focused == Some(SetupField::Overwrite));
        self.delete_source
            .set_focused(focused == Some(SetupField::DeleteSource));
    }

    fn refresh_report_hint(&mut self) {
        let Some(path) = self.absolute_report_path() else {
            self.report_abs = None;
            self.report_exists = false;
            self.report_is_dir = false;
            return;
        };
        self.report_is_dir = path.is_dir();
        self.report_exists = path.is_file();
        self.report_abs = Some(path);
    }

    fn absolute_report_path(&self) -> Option<PathBuf> {
        let text = self.report.text.trim();
        if text.is_empty() {
            return None;
        }
        let path = cli::expand_tilde(text);
        Some(if path.is_absolute() {
            path
        } else {
            self.cwd.join(path)
        })
    }

    fn invalidate_scan(&mut self) {
        if self.scanning || self.preview.is_some() || self.pending_start {
            self.generation = self.generation.wrapping_add(1);
            self.scanning = false;
            self.preview = None;
            self.pending_start = false;
        }
    }

    /// The background scan ended without a message (for example a panic).
    pub fn scan_failed(&mut self, text: impl Into<String>) {
        self.scanning = false;
        self.pending_start = false;
        self.set_error(text);
    }

    pub fn set_error(&mut self, text: impl Into<String>) {
        self.message = Some(SetupMessage {
            level: MessageLevel::Error,
            text: text.into(),
        });
    }

    pub fn set_warning(&mut self, text: impl Into<String>) {
        self.message = Some(SetupMessage {
            level: MessageLevel::Warning,
            text: text.into(),
        });
    }

    pub fn jobs_error(&self) -> Option<&'static str> {
        let text = self.jobs.text.trim();
        if text.is_empty() {
            return None;
        }
        match text.parse::<usize>() {
            Ok(0) | Err(_) => Some("jobs must be a positive whole number"),
            Ok(_) => None,
        }
    }

    fn parsed_jobs(&self) -> Result<NonZeroUsize, String> {
        let text = self.jobs.text.trim();
        if text.is_empty() {
            return Ok(default_jobs());
        }
        let value: usize = text
            .parse()
            .map_err(|_| "jobs must be a positive whole number".to_string())?;
        NonZeroUsize::new(value).ok_or_else(|| "jobs must be at least 1".to_string())
    }

    fn build_report_path(&self) -> Result<Option<PathBuf>, String> {
        let Some(path) = self.absolute_report_path() else {
            return Ok(None);
        };
        if path.is_dir() {
            return Err(format!("report path is a directory: {}", path.display()));
        }
        if path.file_name().is_none() {
            return Err(format!("report path has no file name: {}", path.display()));
        }
        if let Some(parent) = path.parent() {
            if parent.exists() && !parent.is_dir() {
                return Err(format!(
                    "report parent is not a directory: {}",
                    parent.display()
                ));
            }
            fs::create_dir_all(parent).map_err(|error| {
                format!(
                    "cannot create report directory {}: {error}",
                    parent.display()
                )
            })?;
        }
        Ok(Some(path))
    }

    pub fn build_run_config(&self, input: &Path) -> Result<Config, String> {
        let jobs = self.parsed_jobs()?;
        let report = self.build_report_path()?;
        Ok(Config {
            input: input.to_path_buf(),
            recursive: self.recursive.checked,
            overwrite: self.overwrite.checked,
            delete_source: self.delete_source.checked,
            jobs,
            no_tui: false,
            report,
            dry_run: false,
        })
    }

    /// Start a preview scan. Returns the request the caller runs off-thread.
    pub fn begin_scan(&mut self) -> Option<ScanRequest> {
        if self.waiting_for_stop {
            self.set_error("the current run is still stopping");
            return None;
        }
        let input_text = self.input.text.trim().to_owned();
        if input_text.is_empty() {
            self.set_error("input folder is empty");
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.scanning = true;
        self.preview = None;
        self.message = None;
        Some(ScanRequest {
            generation: self.generation,
            input_text,
            recursive: self.recursive.checked,
        })
    }

    /// Handle a Start request. A fresh preview starts immediately; otherwise
    /// the caller gets a scan request and the Run begins when it finishes.
    pub fn begin_start(&mut self) -> StartDecision {
        if self.waiting_for_stop {
            self.set_error("the current run is still stopping");
            return StartDecision::None;
        }
        self.message = None;
        if self.scanning {
            self.pending_start = true;
            return StartDecision::Wait;
        }
        if self.preview.is_some() && !self.preview_matches_input() {
            self.preview = None;
        }
        if let Some(preview) = &self.preview {
            if preview.is_empty() {
                return StartDecision::None;
            }
            return self.start_from_preview();
        }
        self.pending_start = true;
        match self.begin_scan() {
            Some(request) => StartDecision::Scan(request),
            None => {
                self.pending_start = false;
                StartDecision::None
            }
        }
    }

    pub fn apply_scan(&mut self, message: ScanMessage) -> StartDecision {
        if message.generation != self.generation {
            return StartDecision::None;
        }
        if message.input_text != self.input.text.trim()
            || message.recursive != self.recursive.checked
        {
            return StartDecision::None;
        }
        self.scanning = false;
        match message.result {
            Err(error) => {
                self.pending_start = false;
                self.set_error(error);
                StartDecision::None
            }
            Ok((input, outcome)) => {
                let empty = outcome.candidates.is_empty();
                self.preview = Some(ScanPreview {
                    input_text: message.input_text,
                    recursive: message.recursive,
                    input,
                    outcome,
                });
                if self.pending_start {
                    self.pending_start = false;
                    if empty {
                        StartDecision::None
                    } else {
                        self.start_from_preview()
                    }
                } else {
                    if !empty {
                        self.message = None;
                    }
                    StartDecision::None
                }
            }
        }
    }

    fn preview_matches_input(&self) -> bool {
        self.preview.as_ref().is_some_and(|preview| {
            preview.input_text == self.input.text.trim()
                && preview.recursive == self.recursive.checked
        })
    }

    fn start_from_preview(&mut self) -> StartDecision {
        let Some(input) = self.preview.as_ref().map(|preview| preview.input.clone()) else {
            return StartDecision::None;
        };
        match self.build_run_config(&input) {
            Ok(config) => {
                let preview = self.preview.take().expect("preview checked");
                StartDecision::Start(config, preview.outcome)
            }
            Err(error) => {
                self.set_error(error);
                StartDecision::None
            }
        }
    }

    pub fn picker_start_dir(&self) -> PathBuf {
        cli::resolve_input(self.input.text.trim())
            .ok()
            .or_else(|| cli::resolve_input("~").ok())
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_else(|| PathBuf::from("."))
    }

    pub fn apply_picker(&mut self, dir: PathBuf) {
        self.input.set_text(dir.display().to_string());
        self.focus.set(SetupField::InputFolder);
        self.message = None;
        self.sync();
    }

    /// Cancel an in-flight preview scan or a pending Start.
    ///
    /// Returns true when something was cancelled; a ready preview is kept.
    pub fn cancel_scan(&mut self) -> bool {
        if self.scanning || self.pending_start {
            self.invalidate_scan();
            self.message = None;
            true
        } else {
            false
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> SetupAction {
        if is_ctrl(key, KeyCode::Char('q')) || is_ctrl(key, KeyCode::Char('c')) {
            return SetupAction::Quit;
        }
        if key.code == KeyCode::F(5) {
            return if self.can_scan() {
                SetupAction::Scan
            } else {
                SetupAction::None
            };
        }
        if is_ctrl(key, KeyCode::Enter) {
            return SetupAction::Start;
        }
        match key.code {
            KeyCode::Tab => {
                self.focus.next();
                return SetupAction::None;
            }
            KeyCode::BackTab => {
                self.focus.prev();
                return SetupAction::None;
            }
            KeyCode::Esc => return SetupAction::Back,
            _ => {}
        }

        if self.is_typing() {
            return self.handle_typing_key(key);
        }

        match key.code {
            KeyCode::Char('?') if !has_ctrl_alt(&key) => SetupAction::None,
            KeyCode::Char('q') if !has_ctrl_alt(&key) => SetupAction::Quit,
            KeyCode::Up | KeyCode::Left => {
                self.focus.prev();
                SetupAction::None
            }
            KeyCode::Down | KeyCode::Right => {
                self.focus.next();
                SetupAction::None
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.activate_focused(),
            _ => SetupAction::None,
        }
    }

    fn handle_typing_key(&mut self, key: KeyEvent) -> SetupAction {
        match key.code {
            KeyCode::Up => {
                self.focus.prev();
                return SetupAction::None;
            }
            KeyCode::Down => {
                self.focus.next();
                return SetupAction::None;
            }
            KeyCode::Enter => {
                self.focus.next();
                return SetupAction::None;
            }
            KeyCode::Backspace => {
                self.edit_focused(|input| {
                    input.delete_char_backward();
                });
                return SetupAction::None;
            }
            KeyCode::Delete => {
                self.edit_focused(|input| {
                    input.delete_char_forward();
                });
                return SetupAction::None;
            }
            KeyCode::Left if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit_focused(|input| input.move_word_left());
                return SetupAction::None;
            }
            KeyCode::Right if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit_focused(|input| input.move_word_right());
                return SetupAction::None;
            }
            KeyCode::Left => {
                self.edit_focused(|input| input.move_left());
                return SetupAction::None;
            }
            KeyCode::Right => {
                self.edit_focused(|input| input.move_right());
                return SetupAction::None;
            }
            KeyCode::Home => {
                self.edit_focused(|input| input.move_home());
                return SetupAction::None;
            }
            KeyCode::End => {
                self.edit_focused(|input| input.move_end());
                return SetupAction::None;
            }
            KeyCode::Char('a') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit_focused(|input| input.move_home());
                return SetupAction::None;
            }
            KeyCode::Char('e') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit_focused(|input| input.move_end());
                return SetupAction::None;
            }
            KeyCode::Char('w') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit_focused(|input| {
                    input.delete_word_backward();
                });
                return SetupAction::None;
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.edit_focused(|input| input.clear());
                return SetupAction::None;
            }
            KeyCode::Char(character) if !has_ctrl_alt(&key) => {
                if self.focused() == Some(SetupField::Jobs) {
                    match character {
                        '0'..='9' => self.edit_focused(|input| input.insert_char(character)),
                        '+' => self.adjust_jobs(1),
                        '-' => self.adjust_jobs(-1),
                        _ => {}
                    }
                } else {
                    self.edit_focused(|input| input.insert_char(character));
                }
                return SetupAction::None;
            }
            _ => {}
        }
        SetupAction::None
    }

    fn edit_focused(&mut self, edit: impl FnOnce(&mut InputState)) {
        let target = match self.focused() {
            Some(SetupField::InputFolder) => &mut self.input,
            Some(SetupField::Jobs) => &mut self.jobs,
            Some(SetupField::Report) => &mut self.report,
            _ => return,
        };
        edit(target);
    }

    fn adjust_jobs(&mut self, delta: i64) {
        let current = self
            .jobs
            .text
            .trim()
            .parse::<i64>()
            .unwrap_or_else(|_| i64::try_from(default_jobs().get()).unwrap_or(i64::MAX));
        let next = current.saturating_add(delta).max(1);
        self.jobs.set_text(next.to_string());
    }

    fn activate_focused(&mut self) -> SetupAction {
        match self.focused() {
            Some(SetupField::Browse) => SetupAction::OpenPicker,
            Some(SetupField::Recursive) => {
                self.recursive.toggle();
                SetupAction::None
            }
            Some(SetupField::Overwrite) => {
                self.overwrite.toggle();
                SetupAction::None
            }
            Some(SetupField::DeleteSource) => {
                self.delete_source.toggle();
                SetupAction::None
            }
            Some(SetupField::Scan) => {
                if self.can_scan() {
                    SetupAction::Scan
                } else {
                    SetupAction::None
                }
            }
            Some(SetupField::Start) => SetupAction::Start,
            Some(SetupField::Quit) => SetupAction::Quit,
            _ => SetupAction::None,
        }
    }
}

fn is_ctrl(key: KeyEvent, code: KeyCode) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == code
}

fn has_ctrl_alt(key: &KeyEvent) -> bool {
    key.modifiers
        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
}

fn display_absolute(path: &Path, cwd: &Path) -> String {
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        cwd.join(path)
    };
    path.display().to_string()
}

/// Count candidates by format, most numerous first.
pub fn format_counts(outcome: &ScanOutcome) -> Vec<(Format, usize)> {
    let mut counts: HashMap<Format, usize> = HashMap::new();
    for candidate in &outcome.candidates {
        *counts.entry(candidate.format).or_default() += 1;
    }
    let mut sorted: Vec<(Format, usize)> = counts.into_iter().collect();
    sorted.sort_by(|left, right| {
        right
            .1
            .cmp(&left.1)
            .then_with(|| left.0.label().cmp(right.0.label()))
    });
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Candidate, OutputKind};
    use crate::tui::app::test_config;
    use std::path::PathBuf;

    fn state() -> SetupState {
        SetupState::from_config(&test_config(PathBuf::from("/in")))
    }

    fn candidate(name: &str) -> Candidate {
        let source = PathBuf::from("/in").join(name);
        Candidate {
            source,
            format: Format::Zip,
            output: PathBuf::from("/in").join(name.trim_end_matches(".zip")),
            output_kind: OutputKind::Container,
            plan_error: None,
        }
    }

    fn outcome(count: usize) -> ScanOutcome {
        ScanOutcome {
            candidates: (0..count)
                .map(|index| candidate(&format!("{index}.zip")))
                .collect(),
            warnings: Vec::new(),
        }
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    #[test]
    fn prefills_from_config() {
        let mut config = test_config(PathBuf::from("/in"));
        config.recursive = true;
        config.delete_source = true;
        config.report = Some(PathBuf::from("out.jsonl"));
        let state = SetupState::from_config(&config);
        assert_eq!(state.input.text, "/in");
        assert!(state.recursive.checked);
        assert!(state.delete_source.checked);
        assert_eq!(state.focused(), Some(SetupField::InputFolder));
        assert!(state.report_abs.is_some());
    }

    #[test]
    fn report_tilde_is_expanded_for_display() {
        if std::env::var_os("HOME").is_none() {
            return;
        }
        let mut config = test_config(PathBuf::from("/in"));
        config.report = Some(PathBuf::from("~/out.jsonl"));
        let state = SetupState::from_config(&config);
        assert!(!state.report.text.starts_with('~'), "{}", state.report.text);
    }

    #[test]
    fn jobs_validation_accepts_empty_and_positive_numbers() {
        let mut state = state();
        assert!(state.jobs_error().is_none());
        state.jobs.set_text("0");
        assert!(state.jobs_error().is_some());
        state.jobs.set_text("abc");
        assert!(state.jobs_error().is_some());
        state.jobs.set_text("8");
        assert!(state.jobs_error().is_none());
    }

    #[test]
    fn jobs_adjustment_saturates_instead_of_panicking() {
        let mut state = state();
        state.focus.set(SetupField::Jobs);
        state.jobs.set_text(i64::MAX.to_string());
        state.handle_key(key(KeyCode::Char('+')));
        assert_eq!(state.jobs.text, i64::MAX.to_string());
        state.jobs.set_text("1");
        state.handle_key(key(KeyCode::Char('-')));
        assert_eq!(state.jobs.text, "1");
    }

    #[test]
    fn report_path_is_absolute_and_directories_are_rejected() {
        let mut state = state();
        state.report.set_text("out.jsonl");
        let config = state.build_run_config(Path::new("/in")).expect("valid");
        let report = config.report.expect("report");
        assert!(report.is_absolute());
        assert!(report.ends_with("out.jsonl"));

        let dir = tempfile::tempdir().expect("tempdir");
        state.report.set_text(dir.path().display().to_string());
        let error = state
            .build_run_config(Path::new("/in"))
            .expect_err("directory rejected");
        assert!(error.contains("is a directory"));
    }

    #[test]
    fn changing_recursive_invalidates_the_preview() {
        let mut state = state();
        state.preview = Some(ScanPreview {
            input_text: "/in".to_string(),
            recursive: false,
            input: PathBuf::from("/in"),
            outcome: outcome(1),
        });
        state.recursive.toggle();
        state.sync();
        assert!(state.preview.is_none());
    }

    #[test]
    fn start_without_preview_requests_a_scan() {
        let mut state = state();
        match state.begin_start() {
            StartDecision::Scan(request) => {
                assert_eq!(request.input_text, "/in");
                assert!(state.scanning);
                assert!(state.pending_start);
            }
            other => panic!("expected scan, got {other:?}"),
        }
    }

    #[test]
    fn scan_result_starts_a_pending_run() {
        let mut state = state();
        let request = state.begin_scan().expect("scan request");
        state.pending_start = true;
        let message = ScanMessage {
            generation: request.generation,
            input_text: request.input_text,
            recursive: request.recursive,
            result: Ok((PathBuf::from("/in"), outcome(2))),
        };
        match state.apply_scan(message) {
            StartDecision::Start(config, scanned) => {
                assert_eq!(scanned.candidates.len(), 2);
                assert_eq!(config.input, PathBuf::from("/in"));
            }
            other => panic!("expected start, got {other:?}"),
        }
        assert!(!state.scanning);
        assert!(state.preview.is_none());
    }

    #[test]
    fn empty_scan_does_not_start() {
        let mut state = state();
        let request = state.begin_scan().expect("scan request");
        state.pending_start = true;
        let message = ScanMessage {
            generation: request.generation,
            input_text: request.input_text,
            recursive: request.recursive,
            result: Ok((PathBuf::from("/in"), outcome(0))),
        };
        assert!(matches!(state.apply_scan(message), StartDecision::None));
        assert!(state.preview.as_ref().is_some_and(ScanPreview::is_empty));
    }

    #[test]
    fn tab_moves_focus_and_space_toggles() {
        let mut state = state();
        assert_eq!(state.focused(), Some(SetupField::InputFolder));
        state.handle_key(key(KeyCode::Tab));
        assert_eq!(state.focused(), Some(SetupField::Browse));
        state.handle_key(key(KeyCode::Tab));
        assert_eq!(state.focused(), Some(SetupField::Recursive));
        state.handle_key(key(KeyCode::Char(' ')));
        assert!(state.recursive.checked);
    }

    #[test]
    fn typing_q_edits_the_folder_instead_of_quitting() {
        let mut state = state();
        assert_eq!(state.handle_key(key(KeyCode::Char('q'))), SetupAction::None);
        assert_eq!(state.input.text, "/inq");
    }

    #[test]
    fn ctrl_enter_starts_from_any_field() {
        let mut state = state();
        assert_eq!(state.handle_key(ctrl(KeyCode::Enter)), SetupAction::Start);
    }

    #[test]
    fn picker_selection_updates_input_and_invalidates_preview() {
        let mut state = state();
        state.preview = Some(ScanPreview {
            input_text: "/in".to_string(),
            recursive: false,
            input: PathBuf::from("/in"),
            outcome: outcome(1),
        });
        state.apply_picker(PathBuf::from("/other"));
        assert_eq!(state.input.text, "/other");
        assert!(state.preview.is_none());
    }
}
