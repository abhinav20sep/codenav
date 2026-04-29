use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};

use crate::ui::theme::Theme;

/// Displays inline call relationships for the current function.
/// Shows callers and callees in a simple list format.
#[allow(dead_code)]
pub struct CallGraphWidget<'a> {
    pub current_symbol: Option<&'a str>,
    pub callers: &'a [String],
    pub callees: &'a [String],
    pub theme: &'a Theme,
}

#[allow(dead_code)]
impl<'a> CallGraphWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let block = Block::default()
            .title(" Call Graph ")
            .borders(Borders::ALL)
            .border_style(self.theme.border_style())
            .style(self.theme.base_style());

        let inner = block.inner(area);
        block.render(area, buf);

        let _symbol_name = match self.current_symbol {
            Some(name) => name,
            None => return,
        };

        let mut y = inner.y;
        let max_y = inner.y + inner.height;

        // Show callers
        if !self.callers.is_empty() && y < max_y {
            let header = Line::from(Span::styled("Callers:", self.theme.accent_style()));
            buf.set_line(inner.x, y, &header, inner.width);
            y += 1;

            for caller in self.callers {
                if y >= max_y {
                    break;
                }
                let line = Line::from(vec![
                    Span::styled(format!("  {}() ", caller), self.theme.base_style()),
                    Span::styled("──▸ ", self.theme.dim_style()),
                    Span::styled("HERE", self.theme.spotlight_style()),
                ]);
                buf.set_line(inner.x, y, &line, inner.width);
                y += 1;
            }
        }

        // Spacer
        if y < max_y && !self.callers.is_empty() && !self.callees.is_empty() {
            y += 1;
        }

        // Show callees
        if !self.callees.is_empty() && y < max_y {
            let header = Line::from(Span::styled("Calls:", self.theme.accent_style()));
            buf.set_line(inner.x, y, &header, inner.width);
            y += 1;

            for callee in self.callees {
                if y >= max_y {
                    break;
                }
                let line = Line::from(vec![
                    Span::styled("  HERE ", self.theme.spotlight_style()),
                    Span::styled("──▸ ", self.theme.dim_style()),
                    Span::styled(format!("{}()", callee), self.theme.base_style()),
                ]);
                buf.set_line(inner.x, y, &line, inner.width);
                y += 1;
            }
        }
    }
}
