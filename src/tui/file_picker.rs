use std::path::Path;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_interact::components::FileExplorerState;
use ratatui_interact::components::file_explorer::FileExplorerMode;
use ratatui_interact::traits::ClickRegionRegistry;

use crate::cli;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerAction {
    Confirm,
    Cancel,
}

pub struct FilePicker {
    pub state: FileExplorerState,
    pub error: Option<String>,
    pub clicks: ClickRegionRegistry<PickerAction>,
}

impl FilePicker {
    pub fn open(start: &Path) -> Self {
        let mut state = FileExplorerState::new(start.to_path_buf());
        let mut error = None;
        if let Err(first) = state.load_entries() {
            let fallback = cli::resolve_input("~")
                .ok()
                .or_else(|| std::env::current_dir().ok());
            match fallback {
                Some(dir) => {
                    state = FileExplorerState::new(dir);
                    if let Err(second) = state.load_entries() {
                        error = Some(format!("cannot read folder: {second}"));
                    }
                }
                None => error = Some(format!("cannot read folder: {first}")),
            }
        }
        Self {
            state,
            error,
            clicks: ClickRegionRegistry::new(),
        }
    }

    pub fn current_dir(&self) -> &Path {
        &self.state.current_dir
    }

    pub fn is_searching(&self) -> bool {
        self.state.mode == FileExplorerMode::Search
    }

    pub fn has_filter(&self) -> bool {
        self.state.filtered_indices.is_some()
    }

    pub fn handle_key(&mut self, key: KeyEvent) -> Option<PickerAction> {
        if self.is_searching() {
            return self.handle_search_key(key);
        }
        if key.code == KeyCode::Esc {
            return Some(PickerAction::Cancel);
        }
        if key.code == KeyCode::Enter && key.modifiers.contains(KeyModifiers::CONTROL) {
            return Some(PickerAction::Confirm);
        }
        match key.code {
            KeyCode::Char('s' | 'S') => return Some(PickerAction::Confirm),
            KeyCode::Enter => {
                self.open_current();
            }
            KeyCode::Backspace => {
                self.go_up();
            }
            KeyCode::Up | KeyCode::Char('k') => self.state.cursor_up(),
            KeyCode::Down | KeyCode::Char('j') => self.state.cursor_down(),
            KeyCode::PageUp => {
                self.state.cursor_index = self.state.cursor_index.saturating_sub(10);
            }
            KeyCode::PageDown => {
                let last = self.state.visible_count().saturating_sub(1);
                self.state.cursor_index = (self.state.cursor_index + 10).min(last);
            }
            KeyCode::Home => self.state.cursor_index = 0,
            KeyCode::End => {
                self.state.cursor_index = self.state.visible_count().saturating_sub(1);
            }
            KeyCode::Char('/') => {
                self.state.start_search();
                self.state.update_filter();
            }
            KeyCode::Char('.') => {
                if let Err(error) = self.state.try_toggle_hidden() {
                    self.error = Some(format!("cannot reread folder: {error}"));
                } else {
                    self.error = None;
                }
            }
            _ => {}
        }
        None
    }

    fn handle_search_key(&mut self, key: KeyEvent) -> Option<PickerAction> {
        match key.code {
            KeyCode::Esc => {
                self.state.cancel_search();
                None
            }
            KeyCode::Enter if key.modifiers.contains(KeyModifiers::CONTROL) => {
                Some(PickerAction::Confirm)
            }
            KeyCode::Enter => {
                // Keep the current filter but return to normal navigation.
                self.state.mode = FileExplorerMode::Browse;
                None
            }
            KeyCode::Backspace => {
                self.state.search_query.pop();
                self.state.update_filter();
                None
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.state.search_query.clear();
                self.state.update_filter();
                None
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.state.search_query.push(character);
                self.state.update_filter();
                None
            }
            _ => None,
        }
    }

    fn open_current(&mut self) {
        let Some(entry) = self.state.current_entry().cloned() else {
            return;
        };
        if !entry.is_dir() {
            return;
        }
        if let Err(error) = self.state.try_enter_directory(entry.path) {
            self.error = Some(format!("cannot open folder: {error}"));
        } else {
            self.error = None;
        }
    }

    fn go_up(&mut self) {
        if let Err(error) = self.state.try_go_up() {
            self.error = Some(format!("cannot open parent folder: {error}"));
        } else {
            self.error = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn picker() -> (tempfile::TempDir, FilePicker) {
        let dir = tempfile::tempdir().expect("tempdir");
        fs::create_dir(dir.path().join("sub")).expect("subdir");
        fs::write(dir.path().join("alpha.txt"), b"a").expect("alpha");
        fs::write(dir.path().join("beta.txt"), b"b").expect("beta");
        let picker = FilePicker::open(dir.path());
        (dir, picker)
    }

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn ctrl(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::CONTROL)
    }

    fn select_name(picker: &mut FilePicker, name: &str) {
        picker.state.cursor_index = picker
            .state
            .entries
            .iter()
            .position(|entry| entry.name == name)
            .unwrap_or_else(|| panic!("missing {name}"));
    }

    #[test]
    fn enters_and_leaves_a_directory() {
        let (dir, mut picker) = picker();
        select_name(&mut picker, "sub");
        assert!(picker.handle_key(key(KeyCode::Enter)).is_none());
        assert_eq!(
            picker.current_dir(),
            dir.path().join("sub").canonicalize().expect("canonical")
        );
        picker.handle_key(key(KeyCode::Backspace));
        assert_eq!(
            picker.current_dir(),
            dir.path().canonicalize().expect("canonical")
        );
    }

    #[test]
    fn select_key_confirms_and_escape_cancels() {
        let (_dir, mut picker) = picker();
        assert_eq!(
            picker.handle_key(key(KeyCode::Char('s'))),
            Some(PickerAction::Confirm)
        );
        assert_eq!(
            picker.handle_key(key(KeyCode::Esc)),
            Some(PickerAction::Cancel)
        );
    }

    #[test]
    fn ctrl_enter_still_confirms_where_reported() {
        let (_dir, mut picker) = picker();
        assert_eq!(
            picker.handle_key(ctrl(KeyCode::Enter)),
            Some(PickerAction::Confirm)
        );
    }

    #[test]
    fn search_filters_and_escape_clears() {
        let (_dir, mut picker) = picker();
        picker.handle_key(key(KeyCode::Char('/')));
        assert!(picker.is_searching());
        for character in "alp".chars() {
            picker.handle_key(key(KeyCode::Char(character)));
        }
        assert_eq!(
            picker
                .state
                .current_entry()
                .map(|entry| entry.name.as_str()),
            Some("alpha.txt")
        );
        picker.handle_key(key(KeyCode::Esc));
        assert!(!picker.is_searching());
        assert!(!picker.has_filter());
    }

    #[test]
    fn enter_keeps_the_search_filter() {
        let (_dir, mut picker) = picker();
        picker.handle_key(key(KeyCode::Char('/')));
        picker.handle_key(key(KeyCode::Char('b')));
        picker.handle_key(key(KeyCode::Enter));
        assert!(!picker.is_searching());
        assert!(picker.has_filter());
    }
}
