use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Cell, Clear, Gauge, Paragraph, Row, Table, TableState, Wrap};

use crate::model::{OutputKind, VerificationTier};
use crate::tui::app::{App, AppMode};
use crate::tui::layout::{centered_fixed, tail};
use crate::tui::setup_ui;
use crate::tui::theme::{AppTheme, GaugeState};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    if area.width < 70 || area.height < 18 {
        // Do not leave stale hit-testing behind when the screen shrinks.
        app.setup.clicks.clear();
        if let Some(picker) = &mut app.picker {
            picker.clicks.clear();
        }
        draw_too_small(frame, &app.theme, area);
        return;
    }

    let theme = app.theme.clone();
    match app.mode {
        AppMode::Setup => {
            setup_ui::draw_setup(frame, app);
            if app.help {
                draw_help(frame, &theme, area);
            }
        }
        AppMode::Dashboard => {
            draw_dashboard(frame, &theme, app);
            if app.finished {
                draw_summary(frame, &theme, app, area);
            }
            if app.help {
                draw_help(frame, &theme, area);
            }
        }
    }
}

fn draw_too_small(frame: &mut Frame, theme: &AppTheme, area: Rect) {
    let block = Block::bordered()
        .title(" Archive Extractor ")
        .title_style(theme.title())
        .border_style(theme.block_border(false));
    let message = Paragraph::new(
        "Terminal too small\nminimum 70 x 18\n\nThe interface resumes when the terminal grows.",
    )
    .style(theme.warning())
    .centered()
    .block(block);
    frame.render_widget(message, area);
}

fn draw_dashboard(frame: &mut Frame, theme: &AppTheme, app: &App) {
    let [header_area, body_area, footer_area] = Layout::vertical([
        Constraint::Length(5),
        Constraint::Min(5),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    draw_header(frame, theme, app, header_area);

    let [table_area, side_area] =
        Layout::horizontal([Constraint::Percentage(58), Constraint::Percentage(42)])
            .areas(body_area);
    draw_table(frame, theme, app, table_area);
    let [detail_area, issues_area] =
        Layout::vertical([Constraint::Percentage(55), Constraint::Percentage(45)]).areas(side_area);
    draw_detail(frame, theme, app, detail_area);
    draw_issues(frame, theme, app, issues_area);
    draw_footer(frame, theme, app, footer_area);
}

fn draw_header(frame: &mut Frame, theme: &AppTheme, app: &App, area: Rect) {
    let block = Block::bordered()
        .title(format!(" Archive Extractor — {}", app.input.display()))
        .title_style(theme.title())
        .border_style(theme.block_border(false));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let [counts_area, options_area, gauge_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);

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
    let state_style = if app.finished {
        if failed > 0 {
            theme.error()
        } else if partial > 0 {
            theme.warning()
        } else {
            theme.success()
        }
    } else if app.stopping || app.paused {
        theme.warning()
    } else {
        theme.accent()
    };
    let counts = Line::from(vec![
        Span::styled("Archives ", theme.dim()),
        Span::styled(
            format!("{}/{}", app.completed, app.total_candidates),
            theme.text(),
        ),
        Span::styled(" · OK ", theme.dim()),
        Span::styled(clean.to_string(), theme.success()),
        Span::styled(" · Partial ", theme.dim()),
        Span::styled(partial.to_string(), theme.warning()),
        Span::styled(" · Failed ", theme.dim()),
        Span::styled(failed.to_string(), theme.error()),
        Span::styled(" · jobs ", theme.dim()),
        Span::styled(app.jobs.to_string(), theme.text()),
        Span::styled(" · ", theme.dim()),
        Span::styled(state, state_style),
    ]);
    frame.render_widget(Paragraph::new(counts), counts_area);
    frame.render_widget(Paragraph::new(options_line(theme, app)), options_area);

    let gauge_state = if app.finished {
        if failed > 0 || partial > 0 {
            GaugeState::FinishedIssues
        } else {
            GaugeState::FinishedClean
        }
    } else if app.stopping {
        GaugeState::Stopping
    } else if app.paused {
        GaugeState::Paused
    } else {
        GaugeState::Running
    };
    let gauge = Gauge::default()
        .ratio(app.progress_ratio().clamp(0.0, 1.0))
        .gauge_style(theme.gauge_style(gauge_state))
        .label(format!("{:.0}%", app.progress_ratio() * 100.0));
    frame.render_widget(gauge, gauge_area);
}

fn options_line(theme: &AppTheme, app: &App) -> Line<'static> {
    let mut spans = Vec::new();
    push_option(
        &mut spans,
        theme,
        "recursive",
        app.run_options.recursive,
        false,
    );
    spans.push(Span::styled(" · ", theme.dim()));
    push_option(
        &mut spans,
        theme,
        "overwrite",
        app.run_options.overwrite,
        false,
    );
    spans.push(Span::styled(" · ", theme.dim()));
    push_option(
        &mut spans,
        theme,
        "del-src",
        app.run_options.delete_source,
        true,
    );
    spans.push(Span::styled(" · jobs ", theme.dim()));
    spans.push(Span::styled(app.run_options.jobs.to_string(), theme.text()));
    spans.push(Span::styled(" · report ", theme.dim()));
    let report = match &app.run_options.report {
        Some(path) => path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        None => "none".to_string(),
    };
    spans.push(Span::styled(report, theme.dim()));
    Line::from(spans)
}

fn push_option(
    spans: &mut Vec<Span<'static>>,
    theme: &AppTheme,
    name: &'static str,
    active: bool,
    destructive: bool,
) {
    if active {
        let style = if destructive {
            theme.warning()
        } else {
            theme.accent()
        };
        spans.push(Span::styled(format!("{name} ✓"), style));
    } else {
        spans.push(Span::styled(name, theme.dim()));
    }
}

fn draw_table(frame: &mut Frame, theme: &AppTheme, app: &App, area: Rect) {
    // The five-column table needs 57 inner columns (name 16, format 7,
    // status 16, entries 9, skip 5, plus four separators). Below that, drop
    // the format column; the detail pane still shows it.
    let wide = area.width >= 59;
    let header_cells: &[&str] = if wide {
        &["ARCHIVE", "FMT", "STATUS", "ENTRIES", "SKIP"]
    } else {
        &["ARCHIVE", "STATUS", "ENTRIES", "SKIP"]
    };
    let header = Row::new(header_cells.iter().copied()).style(
        Style::new()
            .fg(theme.palette.accent_alt)
            .add_modifier(Modifier::BOLD),
    );
    let rows: Vec<Row> = app
        .rows
        .iter()
        .map(|row| {
            let status = Cell::from(format!(
                "{} {}",
                theme.status_glyph(row.status),
                row.status.label()
            ))
            .style(theme.status_style(row.status));
            let skipped_style = if row.skipped > 0 {
                theme.warning()
            } else {
                theme.dim()
            };
            let mut cells = vec![Cell::from(row.name.clone()).style(theme.text())];
            if wide {
                let format = row.format.map(|format| format.label()).unwrap_or("?");
                cells.push(Cell::from(format).style(theme.dim()));
            }
            cells.push(status);
            cells.push(Cell::from(row.entries_label()).style(theme.dim()));
            cells.push(Cell::from(row.skipped.to_string()).style(skipped_style));
            Row::new(cells)
        })
        .collect();

    let widths: Vec<Constraint> = if wide {
        vec![
            Constraint::Min(16),
            Constraint::Length(7),
            Constraint::Length(16),
            Constraint::Length(9),
            Constraint::Length(5),
        ]
    } else {
        vec![
            Constraint::Min(10),
            Constraint::Length(13),
            Constraint::Length(7),
            Constraint::Length(5),
        ]
    };
    let table = Table::new(rows, widths)
        .header(header)
        .block(
            Block::bordered()
                .title(" Archives ")
                .title_style(theme.title())
                .border_style(theme.block_border(false)),
        )
        .row_highlight_style(theme.selection_style())
        .highlight_symbol("> ");
    let mut state = TableState::default().with_selected(Some(app.selected));
    frame.render_stateful_widget(table, area, &mut state);
}

fn draw_detail(frame: &mut Frame, theme: &AppTheme, app: &App, area: Rect) {
    let block = Block::bordered()
        .title(" Detail ")
        .title_style(theme.title())
        .border_style(theme.block_border(false));
    let Some(row) = app.selected_row() else {
        frame.render_widget(
            Paragraph::new(Span::styled("No archives", theme.dim())).block(block),
            area,
        );
        return;
    };

    let mut lines = vec![Line::from(vec![
        Span::styled(row.name.clone(), theme.text().add_modifier(Modifier::BOLD)),
        Span::raw("  "),
        Span::styled(
            format!("{} {}", theme.status_glyph(row.status), row.status.label()),
            theme.status_style(row.status),
        ),
    ])];
    // Errors come first: the detail pane is only a few lines tall at 70x18.
    if let Some(error) = &row.delete_error {
        lines.push(Line::from(Span::styled(
            format!("delete failed: {error}"),
            theme.error(),
        )));
    }
    if let Some(error) = &row.error {
        lines.push(Line::from(Span::styled(
            format!("error: {error}"),
            theme.error(),
        )));
    }
    lines.push(labeled_line(
        theme,
        "source",
        row.source.display().to_string(),
    ));
    lines.push(labeled_line(
        theme,
        "output",
        row.output.display().to_string(),
    ));
    lines.push(Line::from(Span::styled(
        format!(
            "{} · {}{}",
            row.format.map(|format| format.label()).unwrap_or("?"),
            row.tier.map(tier_label).unwrap_or("?"),
            match row.output_kind {
                Some(OutputKind::Container) => " · dir",
                Some(OutputKind::SingleFile) => " · file",
                None => "",
            }
        ),
        theme.dim(),
    )));
    lines.push(Line::from(vec![
        Span::styled("ok ", theme.dim()),
        Span::styled(row.ok.to_string(), theme.success()),
        Span::styled(" · resumed ", theme.dim()),
        Span::styled(row.resumed.to_string(), theme.text()),
        Span::styled(" · skip ", theme.dim()),
        Span::styled(
            row.skipped.to_string(),
            if row.skipped > 0 {
                theme.warning()
            } else {
                theme.dim()
            },
        ),
    ]));
    if !row.current.is_empty() {
        lines.push(labeled_line(theme, "current", row.current.clone()));
    }
    if row.source_deleted {
        lines.push(Line::from(Span::styled("source deleted", theme.success())));
    }
    if row.duration_ms > 0 {
        lines.push(Line::from(Span::styled(
            format!("duration {} ms", row.duration_ms),
            theme.dim(),
        )));
    }

    let paragraph = Paragraph::new(lines).block(block).wrap(Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

fn labeled_line(theme: &AppTheme, label: &str, value: String) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{label}  "), theme.dim()),
        Span::styled(value, theme.text()),
    ])
}

fn draw_issues(frame: &mut Frame, theme: &AppTheme, app: &App, area: Rect) {
    let block = Block::bordered()
        .title(" Issues ")
        .title_style(theme.title())
        .border_style(theme.block_border(false));
    let height = area.height.saturating_sub(2) as usize;
    let lines: Vec<Line> = app
        .issues
        .iter()
        .rev()
        .take(height.max(1))
        .rev()
        .map(|issue| {
            let style = theme.issue_style(issue.level);
            Line::from(vec![
                Span::styled(theme.issue_glyph(issue.level), style),
                Span::raw(" "),
                Span::styled(issue.text.clone(), style),
            ])
        })
        .collect();
    let paragraph = if lines.is_empty() {
        Paragraph::new(Span::styled("no issues", theme.dim()))
    } else {
        Paragraph::new(lines)
    };
    frame.render_widget(paragraph.block(block).wrap(Wrap { trim: true }), area);
}

fn draw_footer(frame: &mut Frame, theme: &AppTheme, app: &App, area: Rect) {
    let (prefix, prefix_style) = if app.paused {
        (Some("PAUSED"), theme.warning())
    } else if app.stopping {
        (Some("STOPPING"), theme.warning())
    } else if app.finished {
        let (_, partial, failed) = app.status_counts();
        let style = if failed > 0 {
            theme.error()
        } else if partial > 0 {
            theme.warning()
        } else {
            theme.success()
        };
        (None, style)
    } else {
        (None, theme.dim())
    };

    let hints: &[(&'static str, &'static str)] = if app.finished {
        &[("q", "quit"), ("r", "setup")]
    } else if app.stopping {
        &[("waiting", "for in-flight entries"), ("p", "pause")]
    } else {
        &[
            ("q", "stop"),
            ("p", "pause"),
            ("r", "setup"),
            ("↑/↓", "select"),
            ("?", "help"),
        ]
    };

    let mut spans = Vec::new();
    if let Some(prefix) = prefix {
        spans.push(Span::styled(format!("{prefix} · "), prefix_style));
    }
    for (index, (key, text)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", theme.dim()));
        }
        spans.push(Span::styled(*key, theme.accent()));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(*text, theme.dim()));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_help(frame: &mut Frame, theme: &AppTheme, area: Rect) {
    let area = centered_fixed(area, 74, 18);
    frame.render_widget(Clear, area);

    let lines = vec![
        Line::from(Span::styled("Setup", theme.heading())),
        key_line(theme, "Tab / Shift+Tab", "move focus"),
        key_line(theme, "Space / Enter", "toggle or activate"),
        key_line(theme, "Ctrl+Enter", "start"),
        key_line(theme, "F5", "scan preview"),
        key_line(theme, "Esc / Ctrl+Q", "back or quit"),
        Line::from(""),
        Line::from(Span::styled("Run", theme.heading())),
        key_line(theme, "q / Esc / Ctrl-C", "stop; on summary, exit"),
        key_line(theme, "p", "pause / resume"),
        key_line(theme, "r", "folder and options"),
        key_line(theme, "↑/↓ or j/k", "select archive"),
        key_line(theme, "?", "close this help"),
        Line::from(Span::styled(
            "Corrupt entries are skipped automatically.",
            theme.dim(),
        )),
    ];
    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(" Help ")
                    .title_style(theme.title())
                    .border_style(theme.block_border(true)),
            )
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn key_line(theme: &AppTheme, key: &'static str, text: &'static str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key:<17}"), theme.accent()),
        Span::styled(text, theme.dim()),
    ])
}

fn draw_summary(frame: &mut Frame, theme: &AppTheme, app: &App, area: Rect) {
    let area = centered_fixed(area, 76, 20);
    frame.render_widget(Clear, area);

    let mut lines: Vec<Line> = Vec::new();
    if app.no_archives {
        lines.push(Line::from(Span::styled(
            "No archives found",
            theme.warning(),
        )));
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Press r to review options · q to exit",
            theme.dim(),
        )));
    } else {
        lines.push(Line::from(Span::styled("Run complete", theme.title())));
        if let Some(summary) = &app.summary {
            lines.push(Line::from(vec![
                Span::styled(format!("{} archives: ", summary.started), theme.dim()),
                Span::styled(format!("{} clean", summary.clean), theme.success()),
                Span::styled(", ", theme.dim()),
                Span::styled(format!("{} partial", summary.partial), theme.warning()),
                Span::styled(", ", theme.dim()),
                Span::styled(format!("{} failed", summary.failed), theme.error()),
            ]));
            lines.push(Line::from(Span::styled(
                format!(
                    "entries: {} total, {} ok ({} resumed), {} skipped",
                    summary.entries_total,
                    summary.entries_ok,
                    summary.entries_resumed,
                    summary.entries_skipped
                ),
                theme.dim(),
            )));
            lines.push(Line::from(Span::styled(
                format!(
                    "sources: {} deleted, {} kept",
                    summary.sources_deleted, summary.sources_kept
                ),
                theme.dim(),
            )));
            if summary.interrupted {
                lines.push(Line::from(Span::styled(
                    "run was interrupted",
                    theme.warning(),
                )));
            }
            if summary.not_started > 0 {
                lines.push(Line::from(Span::styled(
                    format!("{} archives were not started", summary.not_started),
                    theme.warning(),
                )));
            }
            if let Some(path) = &summary.report_path {
                lines.push(Line::from(Span::styled(
                    format!("report: {}", tail(&path.display().to_string(), 60)),
                    theme.dim(),
                )));
            }
            if !summary.problems.is_empty() {
                lines.push(Line::from(""));
                lines.push(Line::from(Span::styled("Problems", theme.warning())));
                for problem in summary.problems.iter().take(3) {
                    lines.push(Line::from(Span::styled(
                        format!("• {}", tail(problem, 68)),
                        theme.warning(),
                    )));
                }
                if summary.problems_total > 3 {
                    lines.push(Line::from(Span::styled(
                        format!("… {} more", summary.problems_total - 3),
                        theme.dim(),
                    )));
                }
            }
        } else {
            let (clean, partial, failed) = app.status_counts();
            lines.push(Line::from(vec![
                Span::styled(format!("{} archives: ", app.rows.len()), theme.dim()),
                Span::styled(format!("{clean} clean"), theme.success()),
                Span::styled(", ", theme.dim()),
                Span::styled(format!("{partial} partial"), theme.warning()),
                Span::styled(", ", theme.dim()),
                Span::styled(format!("{failed} failed"), theme.error()),
            ]));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "Press r to review options · q to exit",
            theme.dim(),
        )));
    }

    frame.render_widget(
        Paragraph::new(lines)
            .block(
                Block::bordered()
                    .title(" Summary ")
                    .title_style(theme.title())
                    .border_style(theme.block_border(true)),
            )
            .wrap(Wrap { trim: true }),
        area,
    );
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
    use crate::model::{ArchiveStatus, Candidate, Format, SkipReason, SkippedEntry};
    use crate::tui::app::test_config;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;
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

    fn render(app: &mut App, width: u16, height: u16) -> String {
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
        let config = test_config(PathBuf::from("/in"));
        let mut app = App::new(&config);
        app.theme = crate::tui::theme::AppTheme::color();
        app.begin_dashboard(&config);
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
    fn renders_setup_before_any_run() {
        let config = test_config(PathBuf::from("/in"));
        let mut app = App::new(&config);
        app.theme = crate::tui::theme::AppTheme::color();
        let text = render(&mut app, 100, 24);
        assert!(text.contains("Run setup"), "{text}");
        assert!(text.contains("Start"), "{text}");
    }

    #[test]
    fn renders_running_table_and_detail() {
        let mut app = running_app();
        let text = render(&mut app, 110, 32);
        assert!(text.contains("Archive Extractor"), "{text}");
        assert!(text.contains("RUN"), "{text}");
        assert!(text.contains("PENDING"), "{text}");
        assert!(text.contains("img/0007.jpg"), "{text}");
        assert!(text.contains("Issues"), "{text}");
    }

    #[test]
    fn renders_active_run_options_in_the_header() {
        let mut app = running_app();
        app.run_options.recursive = true;
        app.run_options.delete_source = true;
        app.run_options.report = Some(PathBuf::from("/in/report.jsonl"));
        let text = render(&mut app, 110, 32);
        assert!(text.contains("recursive ✓"), "{text}");
        assert!(text.contains("del-src ✓"), "{text}");
        assert!(text.contains("report.jsonl"), "{text}");
    }

    #[test]
    fn renders_paused_and_stopping_states() {
        let mut app = running_app();
        app.paused = true;
        assert!(render(&mut app, 110, 32).contains("PAUSED"));
        app.paused = false;
        app.stopping = true;
        assert!(render(&mut app, 110, 32).contains("STOPPING"));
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
        let text = render(&mut app, 110, 32);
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
            problems_total: 1,
        })));
        let text = render(&mut app, 110, 32);
        assert!(text.contains("Summary"), "{text}");
        assert!(text.contains("clean"), "{text}");
        assert!(text.contains("report: /in/report.jsonl"), "{text}");
        assert!(text.contains("Press r to review options"), "{text}");
    }

    #[test]
    fn renders_help_overlay() {
        let mut app = running_app();
        app.help = true;
        let text = render(&mut app, 110, 32);
        assert!(text.contains("Help"), "{text}");
        assert!(text.contains("Setup"), "{text}");
        assert!(text.contains("move focus"), "{text}");
        assert!(text.contains("folder and options"), "{text}");
    }

    #[test]
    fn renders_no_archives_summary_with_setup_hint() {
        let config = test_config(PathBuf::from("/in"));
        let mut app = App::new(&config);
        app.theme = crate::tui::theme::AppTheme::color();
        app.begin_dashboard(&config);
        app.handle_event(&RunEvent::NoArchives);
        let text = render(&mut app, 110, 32);
        assert!(text.contains("No archives found"), "{text}");
        assert!(text.contains("Press r to review options"), "{text}");
    }

    #[test]
    fn renders_too_small_message() {
        let mut app = running_app();
        let text = render(&mut app, 60, 15);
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
        let text = render(&mut app, 110, 32);
        assert!(text.contains("img/0007.jpg"), "{text}");
        assert!(text.contains("crc"), "{text}");
    }

    fn find_text(buffer: &ratatui::buffer::Buffer, needle: &str) -> Option<(u16, u16)> {
        let area = buffer.area;
        let wanted: Vec<char> = needle.chars().collect();
        for y in area.y..area.y + area.height {
            let symbols: Vec<&str> = (area.x..area.x + area.width)
                .map(|x| buffer.cell((x, y)).map_or(" ", |cell| cell.symbol()))
                .collect();
            for x in 0..symbols.len() {
                let matched = wanted.iter().enumerate().all(|(offset, character)| {
                    symbols
                        .get(x + offset)
                        .and_then(|symbol| symbol.chars().next())
                        == Some(*character)
                });
                if matched {
                    return Some((area.x + x as u16, y));
                }
            }
        }
        None
    }

    #[test]
    fn status_cells_use_the_semantic_palette() {
        let mut app = running_app();
        app.handle_event(&RunEvent::ArchiveFinished(Box::new(
            crate::events::ArchiveResult {
                index: 2,
                total: 2,
                source: PathBuf::from("/in/docs.zip"),
                output: PathBuf::from("/in/docs"),
                output_kind: OutputKind::Container,
                format: Format::Zip,
                status: ArchiveStatus::Clean,
                verification_tier: VerificationTier::PerEntry,
                verification_complete: true,
                stats: crate::extract::SinkStats {
                    entries_ok: 5,
                    entries_resumed: 0,
                    entries_skipped: 0,
                },
                skipped: Vec::new(),
                warnings: Vec::new(),
                error: None,
                source_deleted: false,
                delete_error: None,
                started_at: time::OffsetDateTime::now_utc(),
                duration: Duration::from_millis(10),
            },
        )));
        let backend = TestBackend::new(110, 32);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw(frame, &mut app)).unwrap();
        let buffer = terminal.backend().buffer().clone();
        let (x, y) = find_text(&buffer, "✓ OK").expect("OK status rendered");
        assert_eq!(buffer.cell((x, y)).expect("cell").fg, Color::Green);
    }

    #[test]
    fn no_color_mode_still_renders_textual_statuses() {
        let mut app = running_app();
        app.theme = crate::tui::theme::AppTheme::no_color();
        let text = render(&mut app, 110, 32);
        assert!(text.contains("RUN"), "{text}");
        assert!(text.contains("PENDING"), "{text}");
    }
}
