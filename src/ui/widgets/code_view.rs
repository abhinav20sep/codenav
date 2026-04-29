use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};

use crate::renderer::syntax::HighlightedLine;
use crate::ui::theme::Theme;

#[derive(Debug)]
pub struct CodeViewState {
    pub scroll_offset: usize,
    pub total_lines: usize,
}

impl CodeViewState {
    pub fn new() -> Self {
        Self {
            scroll_offset: 0,
            total_lines: 0,
        }
    }

    pub fn scroll_up(&mut self, amount: usize) {
        self.scroll_offset = self.scroll_offset.saturating_sub(amount);
    }

    pub fn scroll_down(&mut self, amount: usize) {
        let max = self.total_lines.saturating_sub(1);
        self.scroll_offset = (self.scroll_offset + amount).min(max);
    }

    pub fn reset(&mut self) {
        self.scroll_offset = 0;
    }
}

pub struct CodeViewWidget<'a> {
    pub highlighted_lines: Option<&'a [HighlightedLine]>,
    pub state: &'a CodeViewState,
    pub file_name: Option<&'a str>,
    pub spotlight_lines: &'a [usize],
    pub theme: &'a Theme,
    pub focused: bool,
}

impl<'a> CodeViewWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let border_style = if self.focused {
            self.theme.accent_style()
        } else {
            self.theme.border_style()
        };

        let title = match self.file_name {
            Some(name) => format!(" {} ", name),
            None => " Code ".to_string(),
        };

        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(border_style)
            .style(self.theme.base_style());

        let inner = block.inner(area);
        block.render(area, buf);

        let lines = match self.highlighted_lines {
            Some(lines) => lines,
            None => {
                // No file loaded - show placeholder
                let placeholder = Line::from(Span::styled(
                    "Select a file to view code",
                    self.theme.dim_style(),
                ));
                let y = inner.y + inner.height / 2;
                let x = inner.x + (inner.width.saturating_sub(26)) / 2;
                buf.set_line(x, y, &placeholder, inner.width);
                return;
            }
        };

        let visible_height = inner.height as usize;
        let gutter_width = format!("{}", lines.len()).len() + 1;

        let is_spotlight = |line_num: usize| -> bool {
            self.spotlight_lines.contains(&line_num)
        };
        let has_spotlight = !self.spotlight_lines.is_empty();

        for (i, line_idx) in (self.state.scroll_offset..).take(visible_height).enumerate() {
            if line_idx >= lines.len() {
                break;
            }

            let line_num = line_idx + 1;
            let in_spotlight = is_spotlight(line_num);

            // Line number gutter
            let gutter_style = if in_spotlight {
                self.theme.spotlight_style()
            } else {
                self.theme.dim_style()
            };

            let marker = if in_spotlight { "▸▸" } else { "  " };

            let gutter_text = format!("{:>width$} ", line_num, width = gutter_width);

            let y = inner.y + i as u16;
            if y >= inner.y + inner.height {
                break;
            }

            // Build the line
            let mut spans = vec![
                Span::styled(marker, self.theme.spotlight_style()),
                Span::styled(gutter_text, gutter_style),
            ];

            let line_style_modifier = if has_spotlight && !in_spotlight {
                // Dim non-spotlight lines when spotlight is active
                Some(self.theme.dim)
            } else {
                None
            };

            for (style, text) in &lines[line_idx] {
                let final_style = match line_style_modifier {
                    Some(dim_color) => Style::default().fg(dim_color),
                    None => *style,
                };
                spans.push(Span::styled(text.clone(), final_style));
            }

            let line = Line::from(spans);
            buf.set_line(inner.x, y, &line, inner.width);
        }
    }
}
