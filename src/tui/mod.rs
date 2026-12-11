pub mod app;
pub mod ui;

use std::io::IsTerminal;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender, unbounded};
use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyModifiers};

use crate::RunOutcome;
use crate::cli::Config;
use crate::engine::{self, RunObserver};
use crate::events::{RunEvent, RunSummary};
use crate::extract::RunControl;
use app::App;

/// Whether the terminal can host the interactive dashboard.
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

/// One engine run and its channel, owned by the TUI event loop.
struct Session {
    receiver: Receiver<RunEvent>,
    handle: Option<JoinHandle<Result<RunOutcome>>>,
    control: Arc<RunControl>,
}

impl Session {
    fn start(config: &Config) -> Self {
        let control = Arc::new(RunControl::new());
        let (sender, receiver) = unbounded::<RunEvent>();
        let engine_config = config.clone();
        let engine_control = Arc::clone(&control);
        let handle = std::thread::spawn(move || {
            let mut observer = ChannelObserver { sender };
            engine::run_with_observer(&engine_config, engine_control, &mut observer)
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

fn new_app(config: &Config) -> App {
    let mut app = App::new(config.input.clone());
    app.jobs = config.jobs.get();
    app
}

pub fn run(config: &Config) -> Result<RunOutcome> {
    let mut terminal =
        ratatui::try_init().map_err(|error| anyhow!("cannot initialize terminal: {error}"))?;

    let mut run_config = config.clone();
    let mut session = Session::start(&run_config);
    let mut app = new_app(&run_config);

    let mut outcome: Option<RunOutcome> = None;
    let mut engine_error: Option<String> = None;

    loop {
        session.drain(&mut app);

        if session.finished() {
            let joined = session.join();
            // Pick up events sent between the drain above and the join.
            session.drain(&mut app);
            app.finished = true;
            match joined {
                Ok(value) => outcome = Some(value),
                Err(error) => engine_error = Some(format!("{error:#}")),
            }

            if engine_error.is_none()
                && app.fatal.is_none()
                && let Some(root) = app.pending_root.take()
            {
                run_config.input = root;
                session = Session::start(&run_config);
                app = new_app(&run_config);
                outcome = None;
                continue;
            }
        }

        if engine_error.is_some() || app.fatal.is_some() {
            break;
        }

        if let Err(error) = terminal.draw(|frame| ui::draw(frame, &app)) {
            engine_error = Some(format!("cannot draw the terminal: {error}"));
            session.control.stop();
            break;
        }

        if app.quit {
            break;
        }

        match event::poll(Duration::from_millis(100)) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) => {
                    if let Some(root) = handle_key(&mut app, &session.control, key) {
                        match request_root(&mut app, &session.control, root) {
                            RootRequest::StartNow(root) => {
                                run_config.input = root;
                                session = Session::start(&run_config);
                                app = new_app(&run_config);
                                outcome = None;
                            }
                            RootRequest::WaitForStop => {}
                        }
                    }
                }
                Ok(_) => {}
                Err(error) => {
                    engine_error = Some(format!("cannot read terminal events: {error}"));
                    session.control.stop();
                    break;
                }
            },
            Ok(false) => {}
            Err(error) => {
                engine_error = Some(format!("cannot read terminal events: {error}"));
                session.control.stop();
                break;
            }
        }
    }

    ratatui::restore();

    if let Some(error) = engine_error {
        return Err(anyhow!(error));
    }
    if let Some(fatal) = app.fatal {
        return Err(anyhow!(fatal));
    }
    Ok(outcome.unwrap_or(RunOutcome::Issues))
}

/// Handle one key. Returns a new root folder when the change-root prompt was
/// submitted successfully.
fn handle_key(app: &mut App, control: &RunControl, key: KeyEvent) -> Option<PathBuf> {
    if app.root_prompt.is_some() {
        return handle_root_prompt(app, key);
    }

    if app.help {
        if matches!(
            key.code,
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q')
        ) {
            app.help = false;
        }
        return None;
    }

    if app.finished {
        if is_ctrl_c(key) || matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) {
            app.quit = true;
        } else if key.code == KeyCode::Char('r') {
            app.open_root_prompt();
        }
        return None;
    }

    if is_ctrl_c(key) {
        control.stop();
        app.stopping = true;
        return None;
    }

    match key.code {
        KeyCode::Char('q') | KeyCode::Esc => {
            control.stop();
            app.stopping = true;
        }
        KeyCode::Char('p') => {
            if control.is_paused() {
                control.resume();
                app.paused = false;
            } else {
                control.pause();
                app.paused = true;
            }
        }
        KeyCode::Char('r') => app.open_root_prompt(),
        KeyCode::Up | KeyCode::Char('k') => app.select_previous(),
        KeyCode::Down | KeyCode::Char('j') => app.select_next(),
        KeyCode::PageUp => app.select_previous_page(),
        KeyCode::PageDown => app.select_next_page(),
        KeyCode::Home => app.select_first(),
        KeyCode::End => app.select_last(),
        KeyCode::Char('?') => app.help = true,
        _ => {}
    }
    None
}

fn handle_root_prompt(app: &mut App, key: KeyEvent) -> Option<PathBuf> {
    if is_ctrl_c(key) || key.code == KeyCode::Esc {
        app.close_root_prompt();
        return None;
    }

    match key.code {
        KeyCode::Enter => app.submit_root_prompt(),
        KeyCode::Backspace | KeyCode::Delete => {
            app.root_prompt_backspace();
            None
        }
        KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
            app.root_prompt_clear();
            None
        }
        KeyCode::Char(character)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
        {
            app.root_prompt_push(character);
            None
        }
        _ => None,
    }
}

fn is_ctrl_c(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
}

enum RootRequest {
    StartNow(PathBuf),
    WaitForStop,
}

/// Start a new run right away, or stop the current one and remember the root
/// until its thread has finished.
fn request_root(app: &mut App, control: &RunControl, root: PathBuf) -> RootRequest {
    if app.finished {
        RootRequest::StartNow(root)
    } else {
        control.stop();
        app.stopping = true;
        app.pending_root = Some(root);
        RootRequest::WaitForStop
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::RunEvent;
    use crate::model::{Candidate, Format, OutputKind};
    use std::path::PathBuf;

    fn app() -> App {
        let mut app = App::new(PathBuf::from("/in"));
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

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn type_text(app: &mut App, control: &RunControl, text: &str) {
        for character in text.chars() {
            let _ = handle_key(app, control, key(KeyCode::Char(character)));
        }
    }

    #[test]
    fn p_toggles_pause() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('p')));
        assert!(control.is_paused());
        assert!(app.paused);
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('p')));
        assert!(!control.is_paused());
        assert!(!app.paused);
    }

    #[test]
    fn arrows_and_jk_move_selection() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Down));
        assert_eq!(app.selected, 1);
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('j')));
        assert_eq!(app.selected, 1);
        let _ = handle_key(&mut app, &control, key(KeyCode::Up));
        assert_eq!(app.selected, 0);
        let _ = handle_key(&mut app, &control, key(KeyCode::End));
        assert_eq!(app.selected, 1);
        let _ = handle_key(&mut app, &control, key(KeyCode::Home));
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn q_stops_then_quits_on_summary() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('q')));
        assert!(control.is_stopped());
        assert!(app.stopping);
        assert!(!app.quit);

        app.finished = true;
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('q')));
        assert!(app.quit);
    }

    #[test]
    fn question_mark_toggles_help() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('?')));
        assert!(app.help);
        let _ = handle_key(&mut app, &control, key(KeyCode::Esc));
        assert!(!app.help);
    }

    #[test]
    fn r_opens_root_prompt_and_esc_cancels() {
        let control = RunControl::new();
        let mut app = app();
        assert!(handle_key(&mut app, &control, key(KeyCode::Char('r'))).is_none());
        assert!(app.root_prompt.is_some());
        assert!(handle_key(&mut app, &control, key(KeyCode::Esc)).is_none());
        assert!(app.root_prompt.is_none());
    }

    #[test]
    fn prompt_captures_q_instead_of_stopping() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('r')));
        type_text(&mut app, &control, "q");
        assert_eq!(
            app.root_prompt.as_ref().map(|prompt| prompt.text.as_str()),
            Some("q")
        );
        assert!(!control.is_stopped());
        assert!(!app.quit);
    }

    #[test]
    fn submitting_a_folder_returns_the_canonical_root() {
        let control = RunControl::new();
        let dir = tempfile::tempdir().unwrap();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('r')));
        type_text(&mut app, &control, &dir.path().to_string_lossy());

        let root = handle_key(&mut app, &control, key(KeyCode::Enter)).expect("resolved root");
        assert_eq!(root, dir.path().canonicalize().unwrap());
        assert!(app.root_prompt.is_none());
    }

    #[test]
    fn submitting_a_missing_folder_keeps_the_prompt_open() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('r')));
        type_text(&mut app, &control, "/definitely/not/a/folder");

        assert!(handle_key(&mut app, &control, key(KeyCode::Enter)).is_none());
        let prompt = app.root_prompt.as_ref().expect("prompt stays open");
        assert!(
            prompt
                .error
                .as_deref()
                .is_some_and(|error| error.contains("cannot access input folder")),
            "{prompt:?}"
        );
    }

    #[test]
    fn root_prompt_backspace_and_ctrl_u_edit_the_text() {
        let control = RunControl::new();
        let mut app = app();
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('r')));
        type_text(&mut app, &control, "ab");
        let _ = handle_key(&mut app, &control, key(KeyCode::Backspace));
        assert_eq!(
            app.root_prompt.as_ref().map(|prompt| prompt.text.as_str()),
            Some("a")
        );

        let ctrl_u = KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL);
        let _ = handle_key(&mut app, &control, ctrl_u);
        assert_eq!(
            app.root_prompt.as_ref().map(|prompt| prompt.text.as_str()),
            Some("")
        );
    }

    #[test]
    fn r_opens_root_prompt_from_the_summary() {
        let control = RunControl::new();
        let mut app = app();
        app.finished = true;
        let _ = handle_key(&mut app, &control, key(KeyCode::Char('r')));
        assert!(app.root_prompt.is_some());
        assert!(!app.quit);
    }

    #[test]
    fn changing_root_after_finish_starts_immediately() {
        let control = RunControl::new();
        let mut app = app();
        app.finished = true;
        let root = PathBuf::from("/other");
        match request_root(&mut app, &control, root.clone()) {
            RootRequest::StartNow(returned) => assert_eq!(returned, root),
            RootRequest::WaitForStop => panic!("finished runs switch immediately"),
        }
        assert!(!control.is_stopped());
        assert!(app.pending_root.is_none());
    }

    #[test]
    fn changing_root_mid_run_stops_and_queues_it() {
        let control = RunControl::new();
        let mut app = app();
        let root = PathBuf::from("/other");
        assert!(matches!(
            request_root(&mut app, &control, root.clone()),
            RootRequest::WaitForStop
        ));
        assert!(control.is_stopped());
        assert!(app.stopping);
        assert_eq!(app.pending_root, Some(root));
    }
}
