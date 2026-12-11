use ratatui::Frame;
use ratatui::layout::{Constraint, Flex, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span, Text};
use ratatui::widgets::{Block, Cell, Clear, Gauge, Paragraph, Row, Table, TableState, Wrap};

use crate::model::{OutputKind, VerificationTier};
use crate::tui::app::{App, UiStatus};

pub fn draw(frame: &mut Frame, app: &App) {
    let area = frame.area();
    if area.width < 70 || area.height < 18 {
        let block = Block::bordered().title(" Archive Extractor ");
        let message = Paragraph::new(
            "Terminal too small\nminimum 70 x 18\n\nThe run continues in the background.",
        )
        .centered()
        .block(block);
        frame.render_widget(message, area);
        if app.root_prompt.is_some() {
            draw_root_prompt(frame, app, area);
        }
        return;
    }

    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(4),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(area);

    draw_header(frame, app, header_area);

    let [table_area, side_area] =
        Layout::horizontal([Constraint::Percentage(55), Constraint::Percentage(45)])
            .areas(body_area);
    draw_table(frame, app, table_area);
    let [detail_area, issues_area] =
        Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(side_area);
    draw_detail(frame, app, detail_area);
    draw_issues(frame, app, issues_area);
    draw_footer(frame, app, footer_area);

    if app.help {
        draw_help(frame, area);
    } else if app.finished {
        draw_summary(frame, app, area);
    }
    if app.root_prompt.is_some() {
        draw_root_prompt(frame, app, area);
    }
}

fn draw_header(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered().title(format!(" Archive Extractor — {}", app.input.display()));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let (clean, partial, failed) = app.status_counts();
    let state = if app.finished {
        "finished"
    } else if app.stopping {
        "stopping"
    } else if app.paused {
        "paused"
    } else {
        "running"
    };
    let counts = format!(
        "Archives {}/{}   OK {clean}   Partial {partial}   Failed {failed}   workers {}   {state}",
        app.completed, app.total_candidates, app.jobs
    );
    let [counts_area, gauge_area] =
        Layout::vertical([Constraint::Length(1), Constraint::Length(1)]).areas(inner);
    frame.render_widget(Paragraph::new(counts), counts_area);
    let gauge = Gauge::default()
        .ratio(app.progress_ratio().clamp(0.0, 1.0))
        .label(format!("{:.0}%", app.progress_ratio() * 100.0));
    frame.render_widget(gauge, gauge_area);
}

fn draw_table(frame: &mut Frame, app: &App, area: Rect) {
    let header = Row::new(["ARCHIVE", "FMT", "STATUS", "ENTRIES", "SKIP"])
        .style(Style::new().add_modifier(Modifier::BOLD));
    let rows: Vec<Row> = app
        .rows
        .iter()
        .map(|row| {
            let format = row.format.map(|format| format.label()).unwrap_or("?");
            let status = Cell::from(row.status.label()).style(status_style(row.status));
            Row::new(vec![
                Cell::from(row.name.clone()),
                Cell::from(format),
                status,
                Cell::from(row.entries_label()),
                Cell::from(row.skipped.to_string()),
            ])
        })
        .collect();

    let widths = [
        Constraint::Percentage(44),
        Constraint::Percentage(12),
        Constraint::Percentage(18),
        Constraint::Percentage(18),
        Constraint::Percentage(8),
    ];
    let table = Table::new(rows, widths)
        .header(header)
        .block(Block::bordered().title(" Archives "))
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .highlight_symbol("> ");
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_detail(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered().title(" Detail ");
    let Some(row) = app.selected_row() else {
        frame.render_widget(Paragraph::new("No archives").block(block), area);
        return;
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(row.name.clone(), Style::new().add_modifier(Modifier::BOLD)),
            Span::raw(format!("  {}", row.status.label())),
        ]),
        Line::from(format!("source  {}", row.source.display())),
        Line::from(format!("output  {}", row.output.display())),
        Line::from(format!(
            "{} · {}{}",
            row.format.map(|format| format.label()).unwrap_or("?"),
            row.tier.map(tier_label).unwrap_or("?"),
            match row.output_kind {
                Some(OutputKind::Container) => " · directory",
                Some(OutputKind::SingleFile) => " · file",
                None => "",
            }
        )),
        Line::from(format!(
            "ok {} · resumed {} · skipped {}",
            row.ok, row.resumed, row.skipped
        )),
    ];
    if !row.current.is_empty() {
        lines.push(Line::from(format!("current  {}", row.current)));
    }
    if row.source_deleted {
        lines.push(Line::from(Span::styled(
            "source deleted",
            Style::new().fg(Color::Green),
        )));
    }
    if let Some(error) = &row.delete_error {
        lines.push(Line::from(Span::styled(
            format!("delete failed: {error}"),
            Style::new().fg(Color::Red),
        )));
    }
    if let Some(error) = &row.error {
        lines.push(Line::from(Span::styled(
            format!("error: {error}"),
            Style::new().fg(Color::Red),
        )));
    }
    if row.duration_ms > 0 {
        lines.push(Line::from(format!("duration {} ms", row.duration_ms)));
    }

    let paragraph = Paragraph::new(lines).block(block).wrap(Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

fn draw_issues(frame: &mut Frame, app: &App, area: Rect) {
    let block = Block::bordered().title(" Issues ");
    let height = area.height.saturating_sub(2) as usize;
    let lines: Vec<Line> = app
        .issues
        .iter()
        .rev()
        .take(height.max(1))
        .rev()
        .map(|issue| Line::from(issue.clone()))
        .collect();
    let paragraph = Paragraph::new(lines).block(block).wrap(Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

fn draw_footer(frame: &mut Frame, app: &App, area: Rect) {
    let state = if app.paused {
        "PAUSED · "
    } else if app.stopping {
        "STOPPING · "
    } else {
        ""
    };
    let help = if let Some(root) = &app.pending_root {
        format!(
            "switching input folder to {} when the run ends",
            root.display()
        )
    } else if app.finished {
        "q quit · r change folder".to_string()
    } else {
        "q stop · p pause · r folder · ↑/↓ select · ? help".to_string()
    };
    frame.render_widget(
        Paragraph::new(format!("{state}{help}")).style(Style::new().fg(Color::DarkGray)),
        area,
    );
}

fn draw_help(frame: &mut Frame, area: Rect) {
    let area = centered(area, 62, 70);
    let text = Text::from(vec![
        Line::from("Keys").style(Style::new().add_modifier(Modifier::BOLD)),
        Line::from("q / Esc / Ctrl-C   stop; on the summary, exit"),
        Line::from("p                  pause / resume"),
        Line::from("r                  change input folder"),
        Line::from("↑ / ↓, j / k       select an archive"),
        Line::from("PgUp / PgDn        jump ten archives"),
        Line::from("Home / End         first / last archive"),
        Line::from("?                  close this help"),
        Line::from(""),
        Line::from("Corrupt entries are skipped automatically."),
    ]);
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(text)
            .block(Block::bordered().title(" Help "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_root_prompt(frame: &mut Frame, app: &App, area: Rect) {
    let Some(prompt) = &app.root_prompt else {
        return;
    };
    let area = centered_fixed(area, 76, 10);
    frame.render_widget(Clear, area);

    let inner_width = usize::from(area.width.saturating_sub(4));
    let current = tail(
        &app.input.display().to_string(),
        inner_width.saturating_sub(9),
    );
    let typed = tail(&prompt.text, inner_width.saturating_sub(4));
    let mut lines = vec![
        Line::from(vec![
            Span::styled("current  ", Style::new().fg(Color::DarkGray)),
            Span::raw(current),
        ]),
        Line::from(""),
        Line::from(vec![
            Span::styled("> ", Style::new().fg(Color::Cyan)),
            Span::raw(typed),
            Span::styled("▏", Style::new().fg(Color::Cyan)),
        ]),
    ];
    if let Some(error) = &prompt.error {
        lines.push(Line::from(Span::styled(
            error.clone(),
            Style::new().fg(Color::Red),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter change folder · Esc cancel",
        Style::new().fg(Color::DarkGray),
    )));

    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::bordered().title(" Change input folder "))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn draw_summary(frame: &mut Frame, app: &App, area: Rect) {
    let area = centered(area, 78, 76);
    frame.render_widget(Clear, area);

    let mut lines: Vec<Line> = Vec::new();
    if app.no_archives {
        lines.push(Line::from("No archives found"));
        lines.push(Line::from(""));
        lines.push(Line::from("Press r to change folder · q to exit"));
    } else {
        lines.push(
            Line::from("Run complete".to_string()).style(Style::new().add_modifier(Modifier::BOLD)),
        );
        if let Some(summary) = &app.summary {
            lines.push(Line::from(format!(
                "{} archives: {} clean, {} partial, {} failed",
                summary.started, summary.clean, summary.partial, summary.failed
            )));
            lines.push(Line::from(format!(
                "entries: {} total, {} ok ({} resumed), {} skipped",
                summary.entries_total,
                summary.entries_ok,
                summary.entries_resumed,
                summary.entries_skipped
            )));
            lines.push(Line::from(format!(
                "sources: {} deleted, {} kept",
                summary.sources_deleted, summary.sources_kept
            )));
            if summary.interrupted {
                lines.push(Line::from("run was interrupted"));
            }
            if summary.not_started > 0 {
                lines.push(Line::from(format!(
                    "{} archives were not started",
                    summary.not_started
                )));
            }
            if let Some(path) = &summary.report_path {
                lines.push(Line::from(format!("report: {}", path.display())));
            }
            if !summary.problems.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from("Problems").style(Style::new().add_modifier(Modifier::BOLD)));
                for problem in &summary.problems {
                    lines.push(Line::from(format!("• {problem}")));
                }
            }
        } else {
            let (clean, partial, failed) = app.status_counts();
            lines.push(Line::from(format!(
                "{} archives: {clean} clean, {partial} partial, {failed} failed",
                app.rows.len()
            )));
        }
        lines.push(Line::from(""));
        lines.push(Line::from("Press r to change folder · q to exit"));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .block(Block::bordered().title(" Summary "))
            .wrap(Wrap { trim: true }),
        area,
    );
}

fn centered(area: Rect, percent_x: u16, percent_y: u16) -> Rect {
    let [middle] = Layout::vertical([Constraint::Percentage(percent_y)])
        .flex(Flex::Center)
        .areas(area);
    let [center] = Layout::horizontal([Constraint::Percentage(percent_x)])
        .flex(Flex::Center)
        .areas(middle);
    center
}

fn centered_fixed(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

/// Keep the end of a path visible when it is wider than the dialog.
fn tail(text: &str, max_chars: usize) -> String {
    let max_chars = max_chars.max(1);
    let count = text.chars().count();
    if count <= max_chars {
        return text.to_owned();
    }
    let mut result = String::from("…");
    result.extend(text.chars().skip(count - (max_chars - 1)));
    result
}

fn status_style(status: UiStatus) -> Style {
    match status {
        UiStatus::Pending => Style::new().fg(Color::DarkGray),
        UiStatus::Running => Style::new().fg(Color::Cyan),
        UiStatus::Ok => Style::new().fg(Color::Green),
        UiStatus::Unverified => Style::new().fg(Color::Yellow),
        UiStatus::Partial => Style::new().fg(Color::LightYellow),
        UiStatus::Failed => Style::new().fg(Color::Red),
    }
}

fn tier_label(tier: VerificationTier) -> &'static str {
    match tier {
        VerificationTier::PerEntry => "per-entry",
        VerificationTier::PerStream => "per-stream",
        VerificationTier::HeaderOnly => "header-only",
        VerificationTier::None => "none",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{ArchiveStarted, RunEvent, RunSummary};
    use crate::model::{ArchiveStatus, Candidate, Format, OutputKind, SkipReason, SkippedEntry};
    use crate::tui::app::App;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::path::PathBuf;
    use std::time::Duration;

    fn candidate(name: &str) -> Candidate {
        let source = PathBuf::from("/in").join(name);
        Candidate {
            source: source.clone(),
            format: Format::Zip,
            output: PathBuf::from("/in").join(name.trim_end_matches(".zip")),
            output_kind: OutputKind::Container,
            plan_error: None,
        }
    }

    fn render(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let mut text = String::new();
        for y in 0..height {
            for x in 0..width {
                if let Some(cell) = buffer.cell((x, y)) {
                    text.push_str(cell.symbol());
                }
            }
            text.push('\n');
        }
        text
    }

    fn running_app() -> App {
        let mut app = App::new(PathBuf::from("/in"));
        app.jobs = 4;
        let candidates = vec![candidate("photos.zip"), candidate("docs.zip")];
        app.handle_event(&RunEvent::ScanFinished { candidates });
        app.handle_event(&RunEvent::ArchiveStarted(ArchiveStarted {
            index: 1,
            total: 2,
            source: PathBuf::from("/in/photos.zip"),
            output: PathBuf::from("/in/photos"),
            format: Format::Zip,
            output_kind: OutputKind::Container,
        }));
        app.handle_event(&RunEvent::ArchiveProgress {
            index: 1,
            stats: crate::extract::SinkStats {
                entries_ok: 12,
                entries_resumed: 0,
                entries_skipped: 1,
            },
            current: "img/0007.jpg".to_string(),
        });
        app
    }

    #[test]
    fn renders_running_table_and_detail() {
        let app = running_app();
        let text = render(&app, 110, 32);
        assert!(text.contains("Archive Extractor"), "{text}");
        assert!(text.contains("RUN"), "{text}");
        assert!(text.contains("PENDING"), "{text}");
        assert!(text.contains("img/0007.jpg"), "{text}");
        assert!(text.contains("Issues"), "{text}");
    }

    #[test]
    fn renders_paused_and_stopping_states() {
        let mut app = running_app();
        app.paused = true;
        assert!(render(&app, 110, 32).contains("PAUSED"));
        app.paused = false;
        app.stopping = true;
        assert!(render(&app, 110, 32).contains("STOPPING"));
    }

    #[test]
    fn renders_textual_unverified_status_and_summary() {
        let mut app = running_app();
        app.handle_event(&RunEvent::ArchiveFinished(Box::new(
            crate::events::ArchiveResult {
                index: 1,
                total: 2,
                source: PathBuf::from("/in/photos.zip"),
                output: PathBuf::from("/in/photos"),
                output_kind: OutputKind::Container,
                format: Format::Zip,
                status: ArchiveStatus::Partial,
                verification_tier: VerificationTier::PerEntry,
                verification_complete: false,
                stats: crate::extract::SinkStats {
                    entries_ok: 12,
                    entries_resumed: 0,
                    entries_skipped: 0,
                },
                skipped: Vec::new(),
                warnings: Vec::new(),
                error: None,
                source_deleted: false,
                delete_error: None,
                started_at: time::OffsetDateTime::now_utc(),
                duration: Duration::from_millis(50),
            },
        )));
        let text = render(&app, 110, 32);
        assert!(text.contains("UNVERIFIED"), "{text}");

        app.handle_event(&RunEvent::RunFinished(Box::new(RunSummary {
            total_candidates: 2,
            started: 2,
            clean: 1,
            partial: 1,
            failed: 0,
            entries_total: 13,
            entries_ok: 12,
            entries_resumed: 0,
            entries_skipped: 1,
            sources_deleted: 0,
            sources_kept: 2,
            delete_failures: 0,
            interrupted: false,
            fatal: None,
            not_started: 0,
            report_path: Some(PathBuf::from("/in/report.jsonl")),
            problems: vec!["docs.zip: skipped".to_string()],
        })));
        let text = render(&app, 110, 32);
        assert!(text.contains("Summary"), "{text}");
        assert!(text.contains("clean"), "{text}");
        assert!(text.contains("report: /in/report.jsonl"), "{text}");
        assert!(text.contains("Press r to change folder"), "{text}");
    }

    #[test]
    fn renders_help_overlay() {
        let mut app = running_app();
        app.help = true;
        let text = render(&app, 110, 32);
        assert!(text.contains("Keys"), "{text}");
        assert!(text.contains("pause / resume"), "{text}");
        assert!(text.contains("change input folder"), "{text}");
    }

    #[test]
    fn renders_root_prompt_over_the_dashboard() {
        let mut app = running_app();
        app.open_root_prompt();
        app.root_prompt_push('/');
        app.root_prompt_push('t');
        let text = render(&app, 110, 32);
        assert!(text.contains("Change input folder"), "{text}");
        assert!(text.contains("current"), "{text}");
        assert!(text.contains("/t"), "{text}");
        assert!(text.contains("Enter change folder"), "{text}");
    }

    #[test]
    fn renders_no_archives_summary_with_root_hint() {
        let mut app = App::new(PathBuf::from("/in"));
        app.handle_event(&RunEvent::NoArchives);
        let text = render(&app, 110, 32);
        assert!(text.contains("No archives found"), "{text}");
        assert!(text.contains("Press r to change folder"), "{text}");
    }

    #[test]
    fn renders_too_small_message() {
        let app = running_app();
        let text = render(&app, 60, 15);
        assert!(text.contains("Terminal too small"), "{text}");
    }

    #[test]
    fn skipped_entry_appears_in_issues() {
        let mut app = running_app();
        app.handle_event(&RunEvent::ArchiveFinished(Box::new(
            crate::events::ArchiveResult {
                index: 1,
                total: 2,
                source: PathBuf::from("/in/photos.zip"),
                output: PathBuf::from("/in/photos"),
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
                skipped: vec![SkippedEntry::new(
                    "img/0007.jpg",
                    SkipReason::Crc,
                    "CRC32 mismatch",
                )],
                warnings: Vec::new(),
                error: None,
                source_deleted: false,
                delete_error: None,
                started_at: time::OffsetDateTime::now_utc(),
                duration: Duration::from_millis(50),
            },
        )));
        let text = render(&app, 110, 32);
        assert!(text.contains("img/0007.jpg"), "{text}");
        assert!(text.contains("crc"), "{text}");
    }
}
