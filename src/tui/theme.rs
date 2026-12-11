//! Central color palette for the TUI.
//!
//! The dashboard and the Setup screen share one semantic, ANSI-16 palette so
//! that colors follow the user's terminal theme and work over SSH. Setting
//! `NO_COLOR` (non-empty) switches to a no-color palette that keeps glyphs,
//! bold, and reverse video as focus and severity signals.

use ratatui::style::{Color, Modifier, Style};
use ratatui_interact::components::{ButtonStyle, ButtonVariant, CheckBoxStyle, FileExplorerStyle};
use ratatui_interact::theme::{ColorPalette, Theme};

use crate::tui::app::{IssueLevel, UiStatus};

/// Semantic colors used by the application's own widgets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub accent: Color,
    pub accent_alt: Color,
    pub text: Color,
    pub dim: Color,
    pub border: Color,
    pub border_focus: Color,
    pub success: Color,
    pub warning: Color,
    pub danger: Color,
    pub info: Color,
    pub pending: Color,
    pub running: Color,
    pub unverified: Color,
    pub partial: Color,
    pub failed: Color,
    pub selection_fg: Color,
    pub selection_bg: Color,
}

/// Which state the progress gauge is expressing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GaugeState {
    Running,
    Paused,
    Stopping,
    FinishedClean,
    FinishedIssues,
}

/// Which role a button plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonKind {
    Primary,
    Success,
    Danger,
    Neutral,
}

#[derive(Debug, Clone)]
pub struct AppTheme {
    pub no_color: bool,
    pub palette: Palette,
    interact: Theme,
}

impl AppTheme {
    /// Detect the palette from the environment.
    pub fn detect() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        if no_color {
            Self::no_color()
        } else {
            Self::color()
        }
    }

    /// The standard ANSI-16 semantic palette.
    pub fn color() -> Self {
        let palette = Palette {
            accent: Color::Cyan,
            accent_alt: Color::Blue,
            text: Color::Reset,
            dim: Color::DarkGray,
            border: Color::Gray,
            border_focus: Color::Cyan,
            success: Color::Green,
            warning: Color::Yellow,
            danger: Color::Red,
            info: Color::Cyan,
            pending: Color::DarkGray,
            running: Color::Cyan,
            unverified: Color::Yellow,
            partial: Color::LightRed,
            failed: Color::Red,
            selection_fg: Color::Black,
            selection_bg: Color::Cyan,
        };
        Self {
            no_color: false,
            palette,
            interact: interact_theme(palette),
        }
    }

    /// A palette that never emits a color, only default foreground/background.
    pub fn no_color() -> Self {
        let palette = Palette {
            accent: Color::Reset,
            accent_alt: Color::Reset,
            text: Color::Reset,
            dim: Color::Reset,
            border: Color::Reset,
            border_focus: Color::Reset,
            success: Color::Reset,
            warning: Color::Reset,
            danger: Color::Reset,
            info: Color::Reset,
            pending: Color::Reset,
            running: Color::Reset,
            unverified: Color::Reset,
            partial: Color::Reset,
            failed: Color::Reset,
            selection_fg: Color::Reset,
            selection_bg: Color::Reset,
        };
        Self {
            no_color: true,
            palette,
            interact: interact_theme(palette),
        }
    }

    pub fn interact(&self) -> &Theme {
        &self.interact
    }

    pub fn title(&self) -> Style {
        Style::new()
            .fg(self.palette.accent)
            .add_modifier(Modifier::BOLD)
    }

    pub fn heading(&self) -> Style {
        Style::new()
            .fg(self.palette.accent_alt)
            .add_modifier(Modifier::BOLD)
    }

    pub fn accent(&self) -> Style {
        Style::new().fg(self.palette.accent)
    }

    pub fn accent_bold(&self) -> Style {
        Style::new()
            .fg(self.palette.accent)
            .add_modifier(Modifier::BOLD)
    }

    pub fn text(&self) -> Style {
        Style::new().fg(self.palette.text)
    }

    pub fn dim(&self) -> Style {
        Style::new().fg(self.palette.dim)
    }

    pub fn success(&self) -> Style {
        Style::new().fg(self.palette.success)
    }

    pub fn warning(&self) -> Style {
        Style::new().fg(self.palette.warning)
    }

    pub fn error(&self) -> Style {
        Style::new().fg(self.palette.danger)
    }

    pub fn info(&self) -> Style {
        Style::new().fg(self.palette.info)
    }

    pub fn block_border(&self, focused: bool) -> Style {
        Style::new().fg(if focused {
            self.palette.border_focus
        } else {
            self.palette.border
        })
    }

    pub fn field_label(&self, focused: bool) -> Style {
        if focused {
            self.accent_bold()
        } else {
            self.dim()
        }
    }

    pub fn focus_marker(&self, focused: bool) -> Style {
        if focused {
            self.accent_bold()
        } else {
            self.dim()
        }
    }

    pub fn status_color(&self, status: UiStatus) -> Color {
        match status {
            UiStatus::Pending => self.palette.pending,
            UiStatus::Running => self.palette.running,
            UiStatus::Ok => self.palette.success,
            UiStatus::Unverified => self.palette.unverified,
            UiStatus::Partial => self.palette.partial,
            UiStatus::Failed => self.palette.failed,
        }
    }

    pub fn status_style(&self, status: UiStatus) -> Style {
        let mut style = Style::new().fg(self.status_color(status));
        if matches!(
            status,
            UiStatus::Running | UiStatus::Partial | UiStatus::Failed
        ) {
            style = style.add_modifier(Modifier::BOLD);
        }
        style
    }

    pub fn status_glyph(&self, status: UiStatus) -> &'static str {
        match status {
            UiStatus::Pending => "·",
            UiStatus::Running => "●",
            UiStatus::Ok => "✓",
            UiStatus::Unverified => "!",
            UiStatus::Partial => "▲",
            UiStatus::Failed => "✖",
        }
    }

    pub fn selection_style(&self) -> Style {
        if self.no_color {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        } else {
            Style::new()
                .fg(self.palette.selection_fg)
                .bg(self.palette.selection_bg)
                .add_modifier(Modifier::BOLD)
        }
    }

    pub fn gauge_style(&self, state: GaugeState) -> Style {
        if self.no_color {
            return Style::new().add_modifier(Modifier::REVERSED);
        }
        let color = match state {
            GaugeState::Running => self.palette.running,
            GaugeState::Paused | GaugeState::Stopping => self.palette.warning,
            GaugeState::FinishedClean => self.palette.success,
            GaugeState::FinishedIssues => self.palette.failed,
        };
        Style::new().fg(color)
    }

    pub fn issue_style(&self, level: IssueLevel) -> Style {
        match level {
            IssueLevel::Note => self.dim(),
            IssueLevel::Warning => self.warning(),
            IssueLevel::Error => self.error(),
        }
    }

    pub fn issue_glyph(&self, level: IssueLevel) -> &'static str {
        match level {
            IssueLevel::Note => "·",
            IssueLevel::Warning => "!",
            IssueLevel::Error => "✖",
        }
    }

    pub fn checkbox_style(&self) -> CheckBoxStyle {
        CheckBoxStyle {
            checked_symbol: "[✓]",
            unchecked_symbol: "[ ]",
            focused_fg: self.palette.accent,
            unfocused_fg: self.palette.text,
            disabled_fg: self.palette.dim,
            checked_fg: self.palette.success,
        }
    }

    pub fn button_style(&self, kind: ButtonKind) -> ButtonStyle {
        let (fg, focused_bg) = match kind {
            ButtonKind::Primary => (self.palette.accent, self.palette.accent),
            ButtonKind::Success => (self.palette.success, self.palette.success),
            ButtonKind::Danger => (self.palette.danger, self.palette.danger),
            ButtonKind::Neutral => (self.palette.text, self.palette.border),
        };
        if self.no_color {
            return ButtonStyle {
                variant: ButtonVariant::SingleLine,
                focused_fg: Color::Reset,
                focused_bg: Color::Reset,
                unfocused_fg: Color::Reset,
                unfocused_bg: Color::Reset,
                disabled_fg: Color::Reset,
                pressed_fg: Color::Reset,
                pressed_bg: Color::Reset,
                toggled_fg: Color::Reset,
                toggled_bg: Color::Reset,
            };
        }
        ButtonStyle {
            variant: ButtonVariant::SingleLine,
            focused_fg: self.palette.selection_fg,
            focused_bg,
            unfocused_fg: fg,
            unfocused_bg: Color::Reset,
            disabled_fg: self.palette.dim,
            pressed_fg: self.palette.selection_fg,
            pressed_bg: self.palette.border,
            toggled_fg: self.palette.selection_fg,
            toggled_bg: self.palette.success,
        }
    }

    pub fn file_explorer_style(&self) -> FileExplorerStyle {
        FileExplorerStyle {
            border_style: Style::new().fg(self.palette.border_focus),
            cursor_style: self.selection_style(),
            dir_style: if self.no_color {
                Style::new().add_modifier(Modifier::BOLD)
            } else {
                Style::new()
                    .fg(self.palette.accent_alt)
                    .add_modifier(Modifier::BOLD)
            },
            file_colors: Vec::new(),
            default_file_color: self.palette.dim,
            size_style: self.dim(),
            // The explorer is used as a folder picker: hide multi-select boxes
            // while keeping the column width so files and folders align.
            checkbox_checked: "   ",
            checkbox_unchecked: "   ",
            // Five columns, matching the explorer's hardcoded file icon width.
            dir_icon: "  ▸  ",
            parent_icon: "  ↑  ",
            symlink_icon: "  →  ",
        }
    }
}

fn interact_theme(palette: Palette) -> Theme {
    Theme {
        name: "Archive Extractor".to_string(),
        palette: ColorPalette {
            primary: palette.accent,
            secondary: palette.accent_alt,
            text: palette.text,
            text_dim: palette.dim,
            text_disabled: palette.dim,
            text_placeholder: palette.dim,
            text_muted: palette.dim,
            bg: Color::Reset,
            surface: Color::Reset,
            surface_raised: Color::Reset,
            border_focused: palette.border_focus,
            border: palette.border,
            border_disabled: palette.dim,
            border_accent: palette.accent,
            separator: palette.dim,
            highlight_fg: palette.selection_fg,
            highlight_bg: palette.selection_bg,
            menu_highlight_fg: palette.selection_fg,
            menu_highlight_bg: palette.selection_bg,
            pressed_fg: palette.selection_fg,
            pressed_bg: palette.border,
            success: palette.success,
            warning: palette.warning,
            error: palette.danger,
            info: palette.info,
            diff_add_fg: palette.success,
            diff_add_bg: Color::Reset,
            diff_del_fg: palette.danger,
            diff_del_bg: Color::Reset,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_palette_maps_statuses() {
        let theme = AppTheme::color();
        assert_eq!(theme.status_color(UiStatus::Ok), Color::Green);
        assert_eq!(theme.status_color(UiStatus::Failed), Color::Red);
        assert_eq!(theme.status_color(UiStatus::Partial), Color::LightRed);
    }

    #[test]
    fn no_color_palette_resets_every_role() {
        let theme = AppTheme::no_color();
        assert!(theme.no_color);
        assert_eq!(theme.palette.accent, Color::Reset);
        assert_eq!(theme.palette.failed, Color::Reset);
        assert_eq!(theme.selection_style().bg, None);
        assert!(
            theme
                .selection_style()
                .add_modifier
                .contains(Modifier::REVERSED)
        );
    }
}
