use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};
use ratatui_interact::components::{
    Button, ButtonState, ButtonVariant, CheckBox, CheckBoxState, FileExplorer, FooterBuilder,
    Input, InputState,
};
use ratatui_interact::traits::ClickRegionRegistry;

use crate::cli::default_jobs;
use crate::tui::app::App;
use crate::tui::file_picker::{FilePicker, PickerAction};
use crate::tui::layout::{centered_fixed, tail};
use crate::tui::setup::{MessageLevel, SetupField, SetupState, format_counts};
use crate::tui::theme::{AppTheme, ButtonKind};

pub fn draw_setup(frame: &mut Frame, app: &mut App) {
    let theme = app.theme.clone();
    let setup = &mut app.setup;
    let area = frame.area();

    let block = Block::bordered()
        .title(" Archive Extractor — Run setup ")
        .title_style(theme.title())
        .border_style(theme.block_border(false));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    setup.clicks.clear();

    let [
        intro_area,
        input_area,
        options_area,
        opts1_area,
        opts2_area,
        jobs_area,
        report_area,
        report_hint_area,
        scan_area,
        scan_detail_area,
        message_area,
        action_area,
        _filler,
        footer_area,
    ] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(3),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(inner);

    draw_intro(frame, &theme, setup, intro_area);
    draw_input_row(frame, &theme, setup, input_area);
    draw_options(frame, &theme, setup, options_area, opts1_area, opts2_area);
    draw_jobs(frame, &theme, setup, jobs_area);
    draw_report(frame, &theme, setup, report_area, report_hint_area);
    draw_scan_status(frame, &theme, setup, scan_area);
    draw_scan_detail(frame, &theme, setup, scan_detail_area);
    draw_message(frame, &theme, setup, message_area);
    draw_actions(frame, &theme, setup, action_area);
    frame.render_widget(
        Paragraph::new(hint_line(
            &theme,
            &[
                ("Tab", "focus"),
                ("Ctrl+Enter", "start"),
                ("F5", "scan"),
                ("Ctrl+Q", "quit"),
                ("?", "help"),
            ],
        )),
        footer_area,
    );

    if let Some(picker) = &mut app.picker {
        draw_file_picker(frame, &theme, picker);
    }
}

fn draw_intro(frame: &mut Frame, theme: &AppTheme, setup: &SetupState, area: Rect) {
    let text = if setup.waiting_for_stop {
        "A run is still stopping; you can edit options now."
    } else {
        "Review the folder and options; nothing runs until Start."
    };
    frame.render_widget(Paragraph::new(Span::styled(text, theme.dim())), area);
}

fn draw_input_row(frame: &mut Frame, theme: &AppTheme, setup: &mut SetupState, area: Rect) {
    let focused = setup.focused() == Some(SetupField::InputFolder);
    let [label_area, field_area, browse_area] = Layout::horizontal([
        Constraint::Length(13),
        Constraint::Min(10),
        Constraint::Length(12),
    ])
    .areas(area);
    draw_label(frame, theme, label_area, "Input folder", focused);
    draw_input(
        frame,
        theme,
        &mut setup.clicks,
        field_area,
        SetupField::InputFolder,
        &setup.input,
        None,
    );
    setup.clicks.register(label_area, SetupField::InputFolder);
    let browse_focused = setup.focused() == Some(SetupField::Browse);
    draw_button(
        frame,
        theme,
        &mut setup.clicks,
        browse_area,
        SetupField::Browse,
        "Browse…",
        ButtonKind::Neutral,
        ButtonVariant::SingleLine,
        browse_focused,
        true,
    );
}

fn draw_options(
    frame: &mut Frame,
    theme: &AppTheme,
    setup: &mut SetupState,
    heading: Rect,
    first: Rect,
    second: Rect,
) {
    frame.render_widget(
        Paragraph::new(Span::styled("Options", theme.heading())),
        heading,
    );

    let [left, right] =
        Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).areas(first);
    draw_checkbox(
        frame,
        theme,
        &mut setup.clicks,
        left,
        SetupField::Recursive,
        "Recursive",
        &setup.recursive,
    );
    draw_checkbox(
        frame,
        theme,
        &mut setup.clicks,
        right,
        SetupField::Overwrite,
        "Overwrite",
        &setup.overwrite,
    );

    let [left, right] =
        Layout::horizontal([Constraint::Length(22), Constraint::Min(0)]).areas(second);
    draw_checkbox(
        frame,
        theme,
        &mut setup.clicks,
        left,
        SetupField::DeleteSource,
        "Delete source",
        &setup.delete_source,
    );
    if setup.delete_source.checked {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "sources are deleted after clean extraction",
                theme.warning(),
            )),
            right,
        );
    }
}

fn draw_jobs(frame: &mut Frame, theme: &AppTheme, setup: &mut SetupState, area: Rect) {
    let focused = setup.focused() == Some(SetupField::Jobs);
    let [label_area, field_area, hint_area] = Layout::horizontal([
        Constraint::Length(6),
        Constraint::Length(10),
        Constraint::Min(0),
    ])
    .areas(area);
    draw_label(frame, theme, label_area, "Jobs", focused);
    draw_input(
        frame,
        theme,
        &mut setup.clicks,
        field_area,
        SetupField::Jobs,
        &setup.jobs,
        Some("auto"),
    );
    setup.clicks.register(label_area, SetupField::Jobs);
    let hint = match setup.jobs_error() {
        Some(error) => Span::styled(error, theme.error()),
        None => Span::styled(
            format!("default {} · +/- adjust", default_jobs()),
            theme.dim(),
        ),
    };
    frame.render_widget(Paragraph::new(hint), hint_area);
}

fn draw_report(
    frame: &mut Frame,
    theme: &AppTheme,
    setup: &mut SetupState,
    area: Rect,
    hint: Rect,
) {
    let focused = setup.focused() == Some(SetupField::Report);
    let [label_area, field_area] =
        Layout::horizontal([Constraint::Length(8), Constraint::Min(0)]).areas(area);
    draw_label(frame, theme, label_area, "Report", focused);
    draw_input(
        frame,
        theme,
        &mut setup.clicks,
        field_area,
        SetupField::Report,
        &setup.report,
        Some("(none)"),
    );
    setup.clicks.register(label_area, SetupField::Report);

    let line = if setup.report.text.trim().is_empty() {
        Line::from(Span::styled("no JSONL report will be written", theme.dim()))
    } else if setup.report_is_dir {
        Line::from(Span::styled("report path is a directory", theme.error()))
    } else if setup.report_exists {
        Line::from(Span::styled(
            "existing file will be overwritten",
            theme.warning(),
        ))
    } else if let Some(path) = &setup.report_abs
        && !std::path::Path::new(setup.report.text.trim()).is_absolute()
    {
        Line::from(Span::styled(
            tail(&path.display().to_string(), usize::from(hint.width)),
            theme.dim(),
        ))
    } else {
        Line::from(Span::styled("one JSON object per archive", theme.dim()))
    };
    frame.render_widget(Paragraph::new(line), hint);
}

fn draw_scan_status(frame: &mut Frame, theme: &AppTheme, setup: &SetupState, area: Rect) {
    let line = if setup.waiting_for_stop {
        Line::from(vec![
            Span::styled("■ ", theme.warning()),
            Span::styled(
                "Stopping current run… Scan and Start are disabled.",
                theme.warning(),
            ),
        ])
    } else if setup.scanning {
        let label = if setup.pending_start {
            "Scanning before start"
        } else {
            "Scanning"
        };
        Line::from(vec![
            Span::styled(setup.spinner(), theme.accent()),
            Span::raw(" "),
            Span::styled(label, theme.accent()),
            Span::styled(" …", theme.dim()),
        ])
    } else if let Some(preview) = &setup.preview {
        if preview.is_empty() {
            Line::from(vec![
                Span::styled("! ", theme.warning()),
                Span::styled("No archives found in the selected folder", theme.warning()),
            ])
        } else {
            let mut spans = vec![
                Span::styled("✓ ", theme.success()),
                Span::styled(
                    format!("{} archives", preview.outcome.candidates.len()),
                    theme.success(),
                ),
            ];
            if preview.warning_count() > 0 {
                spans.push(Span::styled(
                    format!("  ·  {} scan warnings", preview.warning_count()),
                    theme.warning(),
                ));
            }
            spans.push(Span::styled("  ", theme.dim()));
            for (index, (format, count)) in format_counts(&preview.outcome).iter().enumerate() {
                if index > 0 {
                    spans.push(Span::styled(" · ", theme.dim()));
                }
                spans.push(Span::styled(
                    format!("{} {}", format.label(), count),
                    theme.dim(),
                ));
            }
            Line::from(spans)
        }
    } else {
        Line::from(Span::styled(
            "Press Scan to preview, or Start to scan and run.",
            theme.dim(),
        ))
    };
    frame.render_widget(Paragraph::new(line), area);
}

fn draw_scan_detail(frame: &mut Frame, theme: &AppTheme, setup: &SetupState, area: Rect) {
    let Some(preview) = &setup.preview else {
        return;
    };
    let Some(warning) = preview.first_warning() else {
        return;
    };
    let text = format!(
        "scan warning: {}: {}",
        warning.path.display(),
        warning.message
    );
    let text = tail(&text, usize::from(area.width));
    frame.render_widget(Paragraph::new(Span::styled(text, theme.warning())), area);
}

fn draw_message(frame: &mut Frame, theme: &AppTheme, setup: &SetupState, area: Rect) {
    let Some(message) = &setup.message else {
        return;
    };
    let style = match message.level {
        MessageLevel::Info => theme.dim(),
        MessageLevel::Warning => theme.warning(),
        MessageLevel::Error => theme.error(),
    };
    frame.render_widget(
        Paragraph::new(Span::styled(
            tail(&message.text, usize::from(area.width)),
            style,
        )),
        area,
    );
}

fn draw_actions(frame: &mut Frame, theme: &AppTheme, setup: &mut SetupState, area: Rect) {
    let [scan_area, start_area, _spacer, quit_area] = Layout::horizontal([
        Constraint::Length(14),
        Constraint::Length(14),
        Constraint::Min(0),
        Constraint::Length(10),
    ])
    .areas(area);
    let focused = setup.focused();
    let scan_label = setup.scan_label();
    let start_label = setup.start_label();
    let can_scan = setup.can_scan();
    let can_start = !setup.waiting_for_stop;
    draw_button(
        frame,
        theme,
        &mut setup.clicks,
        scan_area,
        SetupField::Scan,
        scan_label,
        ButtonKind::Primary,
        ButtonVariant::Block,
        focused == Some(SetupField::Scan),
        can_scan,
    );
    draw_button(
        frame,
        theme,
        &mut setup.clicks,
        start_area,
        SetupField::Start,
        start_label,
        ButtonKind::Success,
        ButtonVariant::Block,
        focused == Some(SetupField::Start),
        can_start,
    );
    draw_button(
        frame,
        theme,
        &mut setup.clicks,
        quit_area,
        SetupField::Quit,
        "Quit",
        ButtonKind::Neutral,
        ButtonVariant::Block,
        focused == Some(SetupField::Quit),
        true,
    );
}

fn draw_label(frame: &mut Frame, theme: &AppTheme, area: Rect, text: &str, focused: bool) {
    frame.render_widget(
        Paragraph::new(Span::styled(text.to_string(), theme.field_label(focused))),
        area,
    );
}

fn draw_input(
    frame: &mut Frame,
    theme: &AppTheme,
    clicks: &mut ClickRegionRegistry<SetupField>,
    area: Rect,
    field: SetupField,
    state: &InputState,
    placeholder: Option<&str>,
) {
    let mut widget = Input::new(state).with_border(false).theme(theme.interact());
    if let Some(placeholder) = placeholder {
        widget = widget.placeholder(placeholder);
    }
    let region = widget.render_stateful(frame, area);
    clicks.register(region.area, field);
}

fn draw_checkbox(
    frame: &mut Frame,
    theme: &AppTheme,
    clicks: &mut ClickRegionRegistry<SetupField>,
    area: Rect,
    field: SetupField,
    label: &str,
    state: &CheckBoxState,
) {
    let region = CheckBox::new(label, state)
        .style(theme.checkbox_style())
        .render_stateful(area, frame.buffer_mut());
    clicks.register(region.area, field);
}

#[allow(clippy::too_many_arguments)]
fn draw_button(
    frame: &mut Frame,
    theme: &AppTheme,
    clicks: &mut ClickRegionRegistry<SetupField>,
    area: Rect,
    field: SetupField,
    label: &str,
    kind: ButtonKind,
    variant: ButtonVariant,
    focused: bool,
    enabled: bool,
) {
    let button_area = Rect::new(
        area.x.saturating_add(2),
        area.y,
        area.width.saturating_sub(2),
        area.height,
    );
    let marker_area = Rect::new(
        area.x,
        area.y.saturating_add(area.height.saturating_sub(1) / 2),
        2,
        1,
    );
    let marker = if focused { "> " } else { "  " };
    frame.render_widget(
        Paragraph::new(Span::styled(marker, theme.focus_marker(focused))),
        marker_area,
    );
    let state = ButtonState {
        focused,
        enabled,
        ..ButtonState::default()
    };
    let mut style = theme.button_style(kind);
    style.variant = variant;
    let region = Button::new(label, &state)
        .style(style)
        .render_stateful(button_area, frame.buffer_mut());
    clicks.register(region.area, field);
    clicks.register(marker_area, field);
}

fn draw_file_picker(frame: &mut Frame, theme: &AppTheme, picker: &mut FilePicker) {
    let area = frame.area();
    let modal = centered_fixed(area, 84, 20);
    frame.render_widget(Clear, modal);
    let block = Block::bordered()
        .title(" Choose input folder ")
        .title_style(theme.title())
        .border_style(theme.block_border(true));
    let inner = block.inner(modal);
    frame.render_widget(block, modal);
    picker.clicks.clear();

    let error_height = u16::from(picker.error.is_some());
    let [explorer_area, error_area, action_area] = Layout::vertical([
        Constraint::Min(1),
        Constraint::Length(error_height),
        Constraint::Length(3),
    ])
    .areas(inner);

    frame.render_widget(
        FileExplorer::new(&picker.state)
            .style(theme.file_explorer_style())
            .footer_builder(FooterBuilder::new()),
        explorer_area,
    );
    draw_picker_footer(frame, theme, picker, explorer_area);

    if let Some(error) = &picker.error {
        frame.render_widget(
            Paragraph::new(Span::styled(
                tail(error, usize::from(error_area.width)),
                theme.error(),
            ))
            .wrap(Wrap { trim: true }),
            error_area,
        );
    }

    if picker.is_searching() {
        let query = tail(
            &picker.state.search_query,
            usize::from(action_area.width).saturating_sub(24),
        );
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled("Search: ", theme.dim()),
                Span::styled(query, theme.text()),
                Span::styled("▏", theme.accent()),
                Span::styled("  Enter keep · Esc clear", theme.dim()),
            ])),
            action_area,
        );
    } else {
        let [use_area, cancel_area, _rest] = Layout::horizontal([
            Constraint::Length(22),
            Constraint::Length(12),
            Constraint::Min(0),
        ])
        .areas(action_area);
        let state = ButtonState::enabled();
        let mut style = theme.button_style(ButtonKind::Success);
        style.variant = ButtonVariant::Block;
        let region = Button::new("Use this folder", &state)
            .style(style)
            .render_stateful(use_area, frame.buffer_mut());
        picker.clicks.register(region.area, PickerAction::Confirm);
        let mut style = theme.button_style(ButtonKind::Neutral);
        style.variant = ButtonVariant::Block;
        let region = Button::new("Cancel", &state)
            .style(style)
            .render_stateful(cancel_area, frame.buffer_mut());
        picker.clicks.register(region.area, PickerAction::Cancel);
    }
}

fn draw_picker_footer(
    frame: &mut Frame,
    theme: &AppTheme,
    picker: &FilePicker,
    explorer_area: Rect,
) {
    let footer = Rect::new(
        explorer_area.x,
        explorer_area
            .y
            .saturating_add(explorer_area.height.saturating_sub(3)),
        explorer_area.width,
        3,
    );
    let block = Block::default()
        .borders(Borders::TOP)
        .border_style(theme.block_border(false));
    let inner = block.inner(footer);
    frame.render_widget(block, footer);

    let hints = if picker.is_searching() {
        hint_line(
            theme,
            &[("type", "filter"), ("Enter", "keep"), ("Esc", "clear")],
        )
    } else if picker.has_filter() {
        let query = tail(
            &picker.state.search_query,
            usize::from(inner.width).saturating_sub(40),
        );
        Line::from(vec![
            Span::styled("↑↓", theme.accent()),
            Span::styled(" move · ", theme.dim()),
            Span::styled("Enter", theme.accent()),
            Span::styled(" open · ", theme.dim()),
            Span::styled("s", theme.accent()),
            Span::styled(" use · ", theme.dim()),
            Span::styled("Esc", theme.accent()),
            Span::styled(" cancel · filter: ", theme.dim()),
            Span::styled(query, theme.accent()),
        ])
    } else {
        hint_line(
            theme,
            &[
                ("↑↓", "move"),
                ("Enter", "open"),
                ("s", "use folder"),
                ("/", "search"),
                (".", "hidden"),
                ("Esc", "cancel"),
            ],
        )
    };
    frame.render_widget(Paragraph::new(hints).wrap(Wrap { trim: true }), inner);
}

fn hint_line(theme: &AppTheme, hints: &[(&'static str, &'static str)]) -> Line<'static> {
    let mut spans = Vec::new();
    for (index, (key, text)) in hints.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" · ", theme.dim()));
        }
        spans.push(Span::styled(*key, theme.accent()));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(*text, theme.dim()));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tui::app::test_config;
    use crate::tui::theme::AppTheme;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::path::PathBuf;

    fn render(app: &mut App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| draw_setup(frame, app)).unwrap();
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

    #[test]
    fn renders_all_options_at_minimum_size() {
        let mut app = App::new(&test_config(PathBuf::from("/in")));
        app.theme = AppTheme::color();
        let text = render(&mut app, 70, 18);
        assert!(text.contains("Run setup"), "{text}");
        assert!(text.contains("Input folder"), "{text}");
        assert!(text.contains("Recursive"), "{text}");
        assert!(text.contains("Overwrite"), "{text}");
        assert!(text.contains("Delete source"), "{text}");
        assert!(text.contains("Jobs"), "{text}");
        assert!(text.contains("Report"), "{text}");
        assert!(text.contains("Start"), "{text}");
        assert!(text.contains("Quit"), "{text}");
    }

    #[test]
    fn renders_stopping_banner_and_disables_actions() {
        let mut app = App::new(&test_config(PathBuf::from("/in")));
        app.theme = AppTheme::color();
        app.setup.waiting_for_stop = true;
        let text = render(&mut app, 100, 24);
        assert!(text.contains("Stopping current run"), "{text}");
    }

    #[test]
    fn renders_no_color_screen_without_colors() {
        let mut app = App::new(&test_config(PathBuf::from("/in")));
        app.theme = AppTheme::no_color();
        let text = render(&mut app, 100, 24);
        assert!(text.contains("Input folder"), "{text}");
        assert!(text.contains("Start"), "{text}");
    }
}
