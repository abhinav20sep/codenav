use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};

use crate::knowledge::concepts::Concept;
use crate::ui::theme::Theme;

#[derive(Debug)]
pub struct ConceptMapState {
    pub selected: usize,
    pub scroll_offset: usize,
}

impl ConceptMapState {
    pub fn new() -> Self {
        Self {
            selected: 0,
            scroll_offset: 0,
        }
    }

    #[allow(dead_code)]
    pub fn move_up(&mut self) {
        if self.selected > 0 {
            self.selected -= 1;
        }
    }

    #[allow(dead_code)]
    pub fn move_down(&mut self, total: usize) {
        if self.selected + 1 < total {
            self.selected += 1;
        }
    }

    #[allow(dead_code)]
    pub fn ensure_visible(&mut self, visible_height: usize) {
        if self.selected < self.scroll_offset {
            self.scroll_offset = self.selected;
        } else if self.selected >= self.scroll_offset + visible_height {
            self.scroll_offset = self.selected - visible_height + 1;
        }
    }
}

pub struct ConceptMapWidget<'a> {
    pub concepts: &'a [Concept],
    pub state: &'a ConceptMapState,
    pub completed_concepts: usize,
    pub theme: &'a Theme,
    pub focused: bool,
}

impl<'a> ConceptMapWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let border_style = if self.focused {
            self.theme.accent_style()
        } else {
            self.theme.border_style()
        };

        let block = Block::default()
            .title(format!(" Concepts ({}) ", self.concepts.len()))
            .borders(Borders::ALL)
            .border_style(border_style)
            .style(self.theme.base_style());

        let inner = block.inner(area);
        block.render(area, buf);

        let visible_height = inner.height as usize;

        for (i, idx) in (self.state.scroll_offset..).take(visible_height).enumerate() {
            if idx >= self.concepts.len() {
                break;
            }
            let concept = &self.concepts[idx];
            let is_selected = idx == self.state.selected;

            // Phase 1: all concepts are pending (no guided tour yet)
            let (icon, icon_style) = if idx < self.completed_concepts {
                ("✓ ", Style::default().fg(self.theme.concept_done))
            } else {
                ("○ ", Style::default().fg(self.theme.concept_pending))
            };

            let name_style = if is_selected {
                self.theme.selected_style().add_modifier(Modifier::BOLD)
            } else {
                self.theme.base_style()
            };

            let count_text = format!(" ({})", concept.entity_ids.len());

            let line = Line::from(vec![
                Span::styled(icon, icon_style),
                Span::styled(&concept.name, name_style),
                Span::styled(count_text, self.theme.dim_style()),
            ]);

            let y = inner.y + i as u16;
            if y < inner.y + inner.height {
                buf.set_line(inner.x, y, &line, inner.width);
            }
        }
    }
}
