pub mod app;
pub mod ui;

use std::io::IsTerminal;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use anyhow::{Result, anyhow};
use crossbeam_channel::{Sender, unbounded};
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

pub fn run(config: &Config) -> Result<RunOutcome> {
    let mut terminal =
        ratatui::try_init().map_err(|error| anyhow!("cannot initialize terminal: {error}"))?;

    let control = Arc::new(RunControl::new());
    let (sender, receiver) = unbounded::<RunEvent>();
    let engine_config = config.clone();
    let engine_control = Arc::clone(&control);
    let mut engine_handle: Option<JoinHandle<Result<RunOutcome>>> =
        Some(std::thread::spawn(move || {
            let mut observer = ChannelObserver { sender };
            engine::run_with_observer(&engine_config, engine_control, &mut observer)
        }));

    let mut app = App::new(config.input.clone());
    app.jobs = config.jobs.get();

    let mut outcome: Option<RunOutcome> = None;
    let mut engine_error: Option<String> = None;

    loop {
        while let Ok(event) = receiver.try_recv() {
            app.handle_event(&event);
        }

        if engine_handle
            .as_ref()
            .is_some_and(|handle| handle.is_finished())
        {
            let handle = engine_handle.take().expect("checked");
            match handle.join() {
                Ok(Ok(value)) => outcome = Some(value),
                Ok(Err(error)) => engine_error = Some(format!("{error:#}")),
                Err(_) => engine_error = Some("the run coordinator panicked".to_string()),
            }
            app.finished = true;
        }

        if engine_error.is_some() || app.fatal.is_some() || app.no_archives {
            break;
        }

        if let Err(error) = terminal.draw(|frame| ui::draw(frame, &app)) {
            engine_error = Some(format!("cannot draw the terminal: {error}"));
            control.stop();
            break;
        }

        if app.finished && app.quit {
            break;
        }

        match event::poll(Duration::from_millis(100)) {
            Ok(true) => match event::read() {
                Ok(Event::Key(key)) => handle_key(&mut app, &control, key),
                Ok(_) => {}
                Err(error) => {
                    engine_error = Some(format!("cannot read terminal events: {error}"));
                    control.stop();
                    break;
                }
            },
            Ok(false) => {}
            Err(error) => {
                engine_error = Some(format!("cannot read terminal events: {error}"));
                control.stop();
                break;
            }
        }
    }

    // Drain the last events so the summary is available on a clean finish.
    while let Ok(event) = receiver.try_recv() {
        app.handle_event(&event);
    }

    ratatui::restore();

    if app.no_archives {
        println!("No archives found");
        return Ok(RunOutcome::Clean);
    }
    if let Some(error) = engine_error {
        return Err(anyhow!(error));
    }
    if let Some(fatal) = app.fatal {
        return Err(anyhow!(fatal));
    }
    Ok(outcome.unwrap_or(RunOutcome::Issues))
}

fn handle_key(app: &mut App, control: &RunControl, key: KeyEvent) {
    if app.help {
        if matches!(
            key.code,
            KeyCode::Char('?') | KeyCode::Esc | KeyCode::Char('q')
        ) {
            app.help = false;
        }
        return;
    }

    if app.finished {
        if matches!(key.code, KeyCode::Char('q') | KeyCode::Esc) || is_ctrl_c(key) {
            app.quit = true;
        }
        return;
    }

    if is_ctrl_c(key) {
        control.stop();
        app.stopping = true;
        return;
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

fn is_ctrl_c(key: KeyEvent) -> bool {
    key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c')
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

    #[test]
    fn p_toggles_pause() {
        let control = RunControl::new();
        let mut app = app();
        handle_key(&mut app, &control, key(KeyCode::Char('p')));
        assert!(control.is_paused());
        assert!(app.paused);
        handle_key(&mut app, &control, key(KeyCode::Char('p')));
        assert!(!control.is_paused());
        assert!(!app.paused);
    }

    #[test]
    fn arrows_and_jk_move_selection() {
        let control = RunControl::new();
        let mut app = app();
        handle_key(&mut app, &control, key(KeyCode::Down));
        assert_eq!(app.selected, 1);
        handle_key(&mut app, &control, key(KeyCode::Char('j')));
        assert_eq!(app.selected, 1);
        handle_key(&mut app, &control, key(KeyCode::Up));
        assert_eq!(app.selected, 0);
        handle_key(&mut app, &control, key(KeyCode::End));
        assert_eq!(app.selected, 1);
        handle_key(&mut app, &control, key(KeyCode::Home));
        assert_eq!(app.selected, 0);
    }

    #[test]
    fn q_stops_then_quits_on_summary() {
        let control = RunControl::new();
        let mut app = app();
        handle_key(&mut app, &control, key(KeyCode::Char('q')));
        assert!(control.is_stopped());
        assert!(app.stopping);
        assert!(!app.quit);

        app.finished = true;
        handle_key(&mut app, &control, key(KeyCode::Char('q')));
        assert!(app.quit);
    }

    #[test]
    fn question_mark_toggles_help() {
        let control = RunControl::new();
        let mut app = app();
        handle_key(&mut app, &control, key(KeyCode::Char('?')));
        assert!(app.help);
        handle_key(&mut app, &control, key(KeyCode::Esc));
        assert!(!app.help);
    }
}
