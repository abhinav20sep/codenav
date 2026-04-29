use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use crate::ui::theme::Theme;

/// Renders breadcrumb: `project > module > file > function`
pub struct BreadcrumbWidget<'a> {
    pub parts: &'a [String],
    pub mode_name: &'a str,
    pub theme: &'a Theme,
}

impl<'a> BreadcrumbWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 {
            return;
        }

        // First line: breadcrumb path
        let mut spans = Vec::new();
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled(" > ", self.theme.dim_style()));
            }
            let style = if i == self.parts.len() - 1 {
                self.theme.accent_style()
            } else {
                self.theme.base_style()
            };
            spans.push(Span::styled(part.as_str(), style));
        }

        if spans.is_empty() {
            spans.push(Span::styled("CodeNav", self.theme.accent_style()));
        }

        let breadcrumb_line = Line::from(spans);
        buf.set_line(area.x, area.y, &breadcrumb_line, area.width);

        // Second line: mode indicator (if space)
        if area.height >= 2 {
            let mode_line = Line::from(vec![
                Span::styled("Mode: ", self.theme.dim_style()),
                Span::styled(self.mode_name, self.theme.spotlight_style()),
            ]);
            buf.set_line(area.x, area.y + 1, &mode_line, area.width);
        }
    }
}
