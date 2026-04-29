use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Modifier;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::ui::theme::Theme;

#[derive(Debug, Clone)]
pub struct FileTreeEntry {
    pub path: PathBuf,
    pub is_dir: bool,
    pub depth: usize,
    pub name: String,
}

#[derive(Debug)]
pub struct FileTreeState {
    pub entries: Vec<FileTreeEntry>,
    pub expanded: HashSet<PathBuf>,
    pub selected: usize,
    pub scroll_offset: usize,
    pub current_file: Option<PathBuf>,
}

impl FileTreeState {
    pub fn new(project_path: &Path) -> Self {
        let mut state = Self {
            entries: Vec::new(),
            expanded: HashSet::new(),
            selected: 0,
            scroll_offset: 0,
            current_file: None,
        };
        state.expanded.insert(project_path.to_path_buf());
        state.rebuild_entries(project_path);
        state
    }

    pub fn rebuild_entries(&mut self, project_path: &Path) {
        self.entries.clear();
        self.collect_entries(project_path, 0);
    }

    fn collect_entries(&mut self, dir: &Path, depth: usize) {
        let mut children: Vec<_> = match std::fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(|e| e.ok())
                .filter(|e| {
                    let name = e.file_name().to_string_lossy().to_string();
                    !name.starts_with('.') && name != "target"
                })
                .collect(),
            Err(_) => return,
        };

        // Sort: directories first, then alphabetical
        children.sort_by(|a, b| {
            let a_dir = a.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let b_dir = b.file_type().map(|t| t.is_dir()).unwrap_or(false);
            match (a_dir, b_dir) {
                (true, false) => std::cmp::Ordering::Less,
                (false, true) => std::cmp::Ordering::Greater,
                _ => a.file_name().cmp(&b.file_name()),
            }
        });

        for entry in children {
            let path = entry.path();
            let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let name = entry.file_name().to_string_lossy().to_string();

            self.entries.push(FileTreeEntry {
                path: path.clone(),
                is_dir,
                depth,
                name,
            });

            if is_dir && self.expanded.contains(&path) {
                self.collect_entries(&path, depth + 1);
            }
        }
    }

    pub fn move_up(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
    }

    pub fn move_down(&mut self) {
        if self.selected + 1 < self.entries.len() {
            self.selected += 1;
        }
    }

    pub fn toggle_expand(&mut self, project_path: &Path) {
        if let Some(entry) = self.entries.get(self.selected) {
            if entry.is_dir {
                let path = entry.path.clone();
                if self.expanded.contains(&path) {
                    self.expanded.remove(&path);
                } else {
                    self.expanded.insert(path);
                }
                self.rebuild_entries(project_path);
                // Clamp selected
                if self.selected >= self.entries.len() {
                    self.selected = self.entries.len().saturating_sub(1);
                }
            }
        }
    }

    pub fn collapse(&mut self, project_path: &Path) {
        if let Some(entry) = self.entries.get(self.selected) {
            if entry.is_dir && self.expanded.contains(&entry.path) {
                let path = entry.path.clone();
                self.expanded.remove(&path);
                self.rebuild_entries(project_path);
                if self.selected >= self.entries.len() {
                    self.selected = self.entries.len().saturating_sub(1);
                }
            }
        }
    }

    pub fn expand(&mut self, project_path: &Path) {
        if let Some(entry) = self.entries.get(self.selected) {
            if entry.is_dir && !self.expanded.contains(&entry.path) {
                let path = entry.path.clone();
                self.expanded.insert(path);
                self.rebuild_entries(project_path);
            }
        }
    }

    pub fn selected_path(&self) -> Option<&PathBuf> {
        self.entries.get(self.selected).map(|e| &e.path)
    }

    /// Adjust scroll_offset so selected is visible.
    #[allow(dead_code)]
    pub fn ensure_visible(&mut self, visible_height: usize) {
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        } else if self.selected >= self.scroll_offset + visible_height {
            self.scroll_offset = self.selected - visible_height + 1;
        }
    }
}

pub struct FileTreeWidget<'a> {
    pub state: &'a FileTreeState,
    pub theme: &'a Theme,
    pub focused: bool,
}

impl<'a> FileTreeWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let border_style = if self.focused {
            self.theme.accent_style()
        } else {
            self.theme.border_style()
        };

        let block = Block::default()
            .title(" Files ")
            .borders(Borders::ALL)
            .border_style(border_style)
            .style(self.theme.base_style());

        let inner = block.inner(area);
        block.render(area, buf);

        let visible_height = inner.height as usize;
        let entries = &self.state.entries;

        for (i, idx) in (self.state.scroll_offset..).take(visible_height).enumerate() {
            if idx >= entries.len() {
                break;
            }
            let entry = &entries[idx];
            let is_selected = idx == self.state.selected;
            let is_current = self
                .state
                .current_file
                .as_ref()
                .is_some_and(|f| *f == entry.path);

            let indent = "  ".repeat(entry.depth);
            let icon = if entry.is_dir {
                if self.state.expanded.contains(&entry.path) {
                    "▾ "
                } else {
                    "▸ "
                }
            } else {
                "  "
            };

            let marker = if is_current { " ◄" } else { "" };

            let style = if is_selected {
                self.theme.selected_style().add_modifier(Modifier::BOLD)
            } else if is_current {
                self.theme.accent_style()
            } else if entry.is_dir {
                self.theme.accent_style()
            } else {
                self.theme.base_style()
            };

            let line = Line::from(vec![
                Span::styled(format!("{}{}", indent, icon), style),
                Span::styled(entry.name.clone(), style),
                Span::styled(marker.to_string(), self.theme.spotlight_style()),
            ]);

            let y = inner.y + i as u16;
            if y < inner.y + inner.height {
                buf.set_line(inner.x, y, &line, inner.width);
            }
        }
    }
}
