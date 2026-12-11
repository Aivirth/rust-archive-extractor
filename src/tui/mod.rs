pub mod app;
pub mod file_picker;
pub mod layout;
pub mod setup;
pub mod setup_ui;
pub mod theme;
pub mod ui;

use std::io;
use std::io::IsTerminal;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender, TryRecvError, unbounded};
use crossterm::event::{
    self, Event, KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui_interact::utils::{MouseCaptureState, set_mouse_capture};

use crate::RunOutcome;
use crate::cli::{self, Config};
use crate::engine::{self, RunObserver};
use crate::events::{RunEvent, RunSummary};
use crate::extract::RunControl;
use crate::scan::{self, ScanOutcome};
use crate::tui::app::{App, AppMode};
use crate::tui::file_picker::{FilePicker, PickerAction};
use crate::tui::setup::{ScanMessage, ScanRequest, SetupAction, SetupField, StartDecision};

/// Whether the terminal can host the interactive TUI.
pub fn available() -> bool {
    let term_ok = std::env::var("TERM")
        .map(|term| term != "dumb")
        .unwrap_or(true);
    std::io::stdin().is_terminal() && std::io::stdout().is_terminal() && term_ok
}

struct ChannelObserver {
    sender: Sender<RunEvent>,
}

impl RunObserver for ChannelObserver {
    fn event(&mut self, event: &RunEvent) {
        let _ = self.sender.send(event.clone());
    }

    fn summary(&mut self, summary: &RunSummary) {
        let _ = self
            .sender
            .send(RunEvent::RunFinished(Box::new(summary.clone())));
    }

    fn no_archives(&mut self) {
        let _ = self.sender.send(RunEvent::NoArchives);
    }
}

/// One extraction run and its channel, owned by the TUI event loop.
struct Session {
    receiver: Receiver<RunEvent>,
    handle: Option<JoinHandle<Result<RunOutcome>>>,
    control: Arc<RunControl>,
}

impl Session {
    fn start(config: &Config, scanned: ScanOutcome) -> Self {
        let control = Arc::new(RunControl::new());
        let (sender, receiver) = unbounded::<RunEvent>();
        let engine_config = config.clone();
        let engine_control = Arc::clone(&control);
        let handle = std::thread::spawn(move || {
            let mut observer = ChannelObserver { sender };
            engine::extract_scanned(&engine_config, engine_control, &mut observer, scanned)
        });
        Self {
            receiver,
            handle: Some(handle),
            control,
        }
    }

    fn drain(&self, app: &mut App) {
        while let Ok(event) = self.receiver.try_recv() {
            app.handle_event(&event);
        }
    }

    fn finished(&self) -> bool {
        self.handle
            .as_ref()
            .is_some_and(|handle| handle.is_finished())
    }

    fn join(&mut self) -> Result<RunOutcome> {
        let handle = self.handle.take().expect("session joined twice");
        match handle.join() {
            Ok(result) => result,
            Err(_) => Err(anyhow!("the run coordinator panicked")),
        }
    }
}

/// One background scan feeding the Setup screen preview.
struct ScanSession {
    receiver: Receiver<ScanMessage>,
    generation: u64,
}

impl ScanSession {
    fn start(request: ScanRequest) -> Self {
        let (sender, receiver) = unbounded();
        let generation = request.generation;
        std::thread::spawn(move || {
            let result = cli::resolve_input(&request.input_text)
                .map(|input| {
                    let outcome = scan::scan(&input, request.recursive);
                    (input, outcome)
                })
                .map_err(|error| format!("{error:#}"));
            let _ = sender.send(ScanMessage {
                generation: request.generation,
                input_text: request.input_text,
                recursive: request.recursive,
                result,
            });
        });
        Self {
            receiver,
            generation,
        }
    }

    fn try_recv(&self) -> Result<ScanMessage, TryRecvError> {
        self.receiver.try_recv()
    }
}

/// Owns mouse capture and turns it off on every exit path, including panics.
struct MouseCapture {
    state: MouseCaptureState,
}

impl MouseCapture {
    fn new() -> Self {
        Self {
            state: MouseCaptureState::disabled(),
        }
    }

    fn set(&mut self, enabled: bool) {
        if !io::stdin().is_terminal() {
            self.state.set_enabled(enabled);
            return;
        }
        let _ = set_mouse_capture(&mut io::stdout(), &mut self.state, enabled);
    }
}

impl Drop for MouseCapture {
    fn drop(&mut self) {
        self.set(false);
    }
}

pub fn run(config: &Config) -> Result<RunOutcome> {
    let mut terminal =
        ratatui::try_init().map_err(|error| anyhow!("cannot initialize terminal: {error}"))?;

    let mut mouse = MouseCapture::new();
    mouse.set(true);

    let mut app = App::new(config);
    app.setup.sync();
    let mut session: Option<Session> = None;
    let mut scan_session: Option<ScanSession> = None;
    let mut last_outcome: Option<RunOutcome> = None;
    let mut error: Option<String> = None;
    let mut tick: u64 = 0;

    loop {
        app.setup.tick = tick;
        tick = tick.wrapping_add(1);
        app.setup.sync();

        if scan_session
            .as_ref()
            .is_some_and(|scan| scan.generation != app.setup.generation())
        {
            scan_session = None;
        }
        let scan_poll = scan_session.as_ref().map(ScanSession::try_recv);
        match scan_poll {
            Some(Ok(message)) => {
                scan_session = None;
                let decision = app.setup.apply_scan(message);
                handle_start_decision(
                    &mut app,
                    &mut session,
                    &mut scan_session,
                    &mut mouse,
                    decision,
                );
            }
            Some(Err(TryRecvError::Disconnected)) => {
                scan_session = None;
                app.setup.scan_failed("scan worker stopped unexpectedly");
            }
            Some(Err(TryRecvError::Empty)) | None => {}
        }

        if let Some(current) = session.as_ref() {
            current.drain(&mut app);
        }
        if session.as_ref().is_some_and(|current| current.finished()) {
            let mut current = session.take().expect("session checked");
            let joined = current.join();
            current.drain(&mut app);
            app.setup.waiting_for_stop = false;
            app.stopping = false;
            match joined {
                Ok(outcome) => last_outcome = Some(outcome),
                Err(join_error) => error = Some(format!("{join_error:#}")),
            }
        }

        if error.is_some() || app.fatal.is_some() {
            break;
        }

        if let Err(draw_error) = terminal.draw(|frame| ui::draw(frame, &mut app)) {
            error = Some(format!("cannot draw the terminal: {draw_error}"));
            stop_session(&session);
            break;
        }

        if app.quit {
            break;
        }

        match event::poll(Duration::from_millis(100)) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) => {
                    handle_key(&mut app, &mut session, &mut scan_session, &mut mouse, key);
                }
                Ok(Event::Mouse(mouse_event)) => {
                    handle_mouse(
                        &mut app,
                        &mut session,
                        &mut scan_session,
                        &mut mouse,
                        mouse_event,
                    );
                }
                Ok(_) => {}
                Err(read_error) => {
                    error = Some(format!("cannot read terminal events: {read_error}"));
                    stop_session(&session);
                    break;
                }
            },
            Ok(false) => {}
            Err(poll_error) => {
                error = Some(format!("cannot read terminal events: {poll_error}"));
                stop_session(&session);
                break;
            }
        }
    }

    stop_session(&session);
    if let Some(mut current) = session.take() {
        match current.join() {
            Ok(outcome) => last_outcome = Some(outcome),
            Err(join_error) => {
                if error.is_none() {
                    error = Some(format!("{join_error:#}"));
                }
            }
        }
        current.drain(&mut app);
    }

    drop(mouse);
    ratatui::restore();

    if let Some(error) = error {
        return Err(anyhow!(error));
    }
    if let Some(fatal) = app.fatal {
        return Err(anyhow!(fatal));
    }
    Ok(last_outcome.unwrap_or(RunOutcome::Clean))
}

fn handle_start_decision(
    app: &mut App,
    session: &mut Option<Session>,
    scan_session: &mut Option<ScanSession>,
    mouse: &mut MouseCapture,
    decision: StartDecision,
) {
    match decision {
        StartDecision::Start(config, scanned) => {
            if session.is_some() {
                return;
            }
            app.begin_dashboard(&config);
            *session = Some(Session::start(&config, scanned));
            mouse.set(false);
        }
        StartDecision::Scan(request) => {
            *scan_session = Some(ScanSession::start(request));
        }
        StartDecision::Wait | StartDecision::None => {}
    }
}

fn dispatch_setup(
    action: SetupAction,
    app: &mut App,
    session: &mut Option<Session>,
    scan_session: &mut Option<ScanSession>,
    mouse: &mut MouseCapture,
) {
    match action {
        SetupAction::None => {}
        SetupAction::Scan => {
            if session.is_some() || !app.setup.can_scan() {
                return;
            }
            if let Some(request) = app.setup.begin_scan() {
                *scan_session = Some(ScanSession::start(request));
            }
        }
        SetupAction::Start => {
            if session.is_some() {
                return;
            }
            let decision = app.setup.begin_start();
            handle_start_decision(app, session, scan_session, mouse, decision);
        }
        SetupAction::Quit => app.quit = true,
        SetupAction::OpenPicker => {
            let start = app.setup.picker_start_dir();
            app.picker = Some(FilePicker::open(&start));
        }
        SetupAction::Back => {
            app.picker = None;
            if app.setup.cancel_scan() {
                return;
            }
            if session.is_some() || app.summary.is_some() {
                app.return_to_dashboard();
                mouse.set(false);
            } else {
                app.quit = true;
            }
        }
    }
}

fn handle_key(
    app: &mut App,
    session: &mut Option<Session>,
    scan_session: &mut Option<ScanSession>,
    mouse: &mut MouseCapture,
    key: KeyEvent,
) {
    if app.mode == AppMode::Setup
        && (is_ctrl(key, KeyCode::Char('q')) || is_ctrl(key, KeyCode::Char('c')))
    {
        app.quit = true;
        return;
    }

    if app.help {
        if matches!(
            key.code,
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q')
        ) {
            app.help = false;
        }
        return;
    }

    if app.mode == AppMode::Setup {
        if app.picker.is_some() {
            let action = app.picker.as_mut().expect("picker checked").handle_key(key);
            match action {
                Some(PickerAction::Confirm) => {
                    let dir = app
                        .picker
                        .as_ref()
                        .expect("picker checked")
                        .current_dir()
                        .to_path_buf();
                    app.setup.apply_picker(dir);
                    app.picker = None;
                }
                Some(PickerAction::Cancel) => app.picker = None,
                None => {}
            }
            return;
        }
        if key.code == KeyCode::Char('?')
            && !app.setup.is_typing()
            && !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            app.help = true;
            return;
        }
        let action = app.setup.handle_key(key);
        dispatch_setup(action, app, session, scan_session, mouse);
        return;
    }

    handle_dashboard_key(app, session, mouse, key);
}

fn handle_dashboard_key(
    app: &mut App,
    session: &mut Option<Session>,
    mouse: &mut MouseCapture,
    key: KeyEvent,
) {
    if app.finished {
        if is_ctrl_c(key) || matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
            app.quit = true;
        } else if key.code == KeyCode::Char('r') {
            app.open_setup();
            mouse.set(true);
        } else if key.code == KeyCode::Char('?') {
            app.help = true;
        }
        return;
    }

    if is_ctrl_c(key) {
        stop_session(session);
        app.stopping = true;
        return;
    }

    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => {
            stop_session(session);
            app.stopping = true;
        }
        KeyCode::Char('p') => toggle_pause(app, session),
        KeyCode::Char('r') => {
            stop_session(session);
            app.stopping = true;
            app.setup.waiting_for_stop = true;
            app.open_setup();
            mouse.set(true);
        }
        KeyCode::Up | KeyCode::Char('k') => app.select_previous(),
        KeyCode::Down | KeyCode::Char('j') => app.select_next(),
        KeyCode::PageUp => app.select_previous_page(),
        KeyCode::PageDown => app.select_next_page(),
        KeyCode::Home => app.select_first(),
        KeyCode::End => app.select_last(),
        KeyCode::Char('?') => app.help = true,
        _ => {}
    }
}

fn handle_mouse(
    app: &mut App,
    session: &mut Option<Session>,
    scan_session: &mut Option<ScanSession>,
    mouse: &mut MouseCapture,
    event: MouseEvent,
) {
    if app.help || app.mode != AppMode::Setup {
        return;
    }
    if event.kind != MouseEventKind::Down(MouseButton::Left) {
        return;
    }

    if app.picker.is_some() {
        let action = app
            .picker
            .as_ref()
            .and_then(|picker| picker.clicks.handle_click(event.column, event.row).copied());
        match action {
            Some(PickerAction::Confirm) => {
                let dir = app
                    .picker
                    .as_ref()
                    .expect("picker checked")
                    .current_dir()
                    .to_path_buf();
                app.setup.apply_picker(dir);
                app.picker = None;
            }
            Some(PickerAction::Cancel) => app.picker = None,
            None => {}
        }
        return;
    }

    let Some(field) = app
        .setup
        .clicks
        .handle_click(event.column, event.row)
        .copied()
    else {
        return;
    };
    app.setup.focus.set(field);
    let action = match field {
        SetupField::InputFolder | SetupField::Jobs | SetupField::Report => SetupAction::None,
        SetupField::Browse => SetupAction::OpenPicker,
        SetupField::Recursive => {
            app.setup.recursive.toggle();
            SetupAction::None
        }
        SetupField::Overwrite => {
            app.setup.overwrite.toggle();
            SetupAction::None
        }
        SetupField::DeleteSource => {
            app.setup.delete_source.toggle();
            SetupAction::None
        }
        SetupField::Scan => SetupAction::Scan,
        SetupField::Start => SetupAction::Start,
        SetupField::Quit => SetupAction::Quit,
    };
    app.setup.sync();
    dispatch_setup(action, app, session, scan_session, mouse);
}

fn stop_session(session: &Option<Session>) {
    if let Some(current) = session {
        current.control.stop();
    }
}

fn toggle_pause(app: &mut App, session: &mut Option<Session>) {
    let Some(current) = session else {
        return;
    };
    if current.control.is_paused() {
        current.control.resume();
        app.paused = false;
    } else {
        current.control.pause();
        app.paused = true;
    }
}

fn is_ctrl(key: KeyEvent, code: KeyCode) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == code
}

fn is_ctrl_c(key: KeyEvent) -> bool {
    is_ctrl(key, KeyCode::Char('c'))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_config;
    use crate::tui::theme::AppTheme;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::path::PathBuf;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn app() -> App {
        let config = test_config(PathBuf::from("/in"));
        let mut app = App::new(&config);
        app.theme = AppTheme::color();
        app
    }

    #[test]
    fn mouse_click_toggles_a_checkbox() {
        let mut app = app();
        let backend = TestBackend::new(100, 24);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| ui::draw(frame, &mut app)).unwrap();
        let region = app
            .setup
            .clicks
            .regions()
            .iter()
            .find(|region| region.data == SetupField::Recursive)
            .expect("recursive region")
            .area;
        let mut session = None;
        let mut scan_session = None;
        let mut mouse = MouseCapture::new();
        handle_mouse(
            &mut app,
            &mut session,
            &mut scan_session,
            &mut mouse,
            MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column: region.x,
                row: region.y,
                modifiers: KeyModifiers::NONE,
            },
        );
        assert!(app.setup.recursive.checked);
    }

    #[test]
    fn escape_returns_to_the_summary_when_one_exists() {
        let mut app = app();
        app.begin_dashboard(&test_config(PathBuf::from("/in")));
        app.finished = true;
        app.summary = Some(RunSummary::default());
        app.open_setup();
        let mut session = None;
        let mut scan_session = None;
        let mut mouse = MouseCapture::new();
        handle_key(
            &mut app,
            &mut session,
            &mut scan_session,
            &mut mouse,
            key(KeyCode::Esc),
        );
        assert_eq!(app.mode, AppMode::Dashboard);
        assert!(app.finished);
    }

    #[test]
    fn escape_cancels_a_pending_scan_instead_of_quitting() {
        let mut app = app();
        assert!(app.setup.begin_scan().is_some());
        let mut session = None;
        let mut scan_session = None;
        let mut mouse = MouseCapture::new();
        handle_key(
            &mut app,
            &mut session,
            &mut scan_session,
            &mut mouse,
            key(KeyCode::Esc),
        );
        assert_eq!(app.mode, AppMode::Setup);
        assert!(!app.setup.scanning);
        assert!(!app.quit);
    }

    #[test]
    fn r_from_a_running_dashboard_opens_setup_without_starting() {
        let mut app = app();
        app.begin_dashboard(&test_config(PathBuf::from("/in")));
        let mut session = None;
        let mut mouse = MouseCapture::new();
        handle_dashboard_key(&mut app, &mut session, &mut mouse, key(KeyCode::Char('r')));
        assert_eq!(app.mode, AppMode::Setup);
        assert!(app.stopping);
        assert!(app.setup.waiting_for_stop);
    }

    #[test]
    fn ctrl_q_quits_even_with_help_open() {
        let mut app = app();
        app.help = true;
        let mut session = None;
        let mut scan_session = None;
        let mut mouse = MouseCapture::new();
        handle_key(
            &mut app,
            &mut session,
            &mut scan_session,
            &mut mouse,
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
        );
        assert!(app.quit);
    }

    #[test]
    fn quitting_setup_exits_without_starting() {
        let mut app = app();
        let mut session = None;
        let mut scan_session = None;
        let mut mouse = MouseCapture::new();
        handle_key(
            &mut app,
            &mut session,
            &mut scan_session,
            &mut mouse,
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::CONTROL),
        );
        assert!(app.quit);
    }
}
