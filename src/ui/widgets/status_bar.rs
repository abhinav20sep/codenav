use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};

use crate::ui::theme::Theme;

/// Renders mode indicator + context-sensitive keybinding hints.
pub struct StatusBarWidget<'a> {
    pub keybindings: &'a [(&'a str, &'a str)], // (key, description)
    pub theme: &'a Theme,
}

impl<'a> StatusBarWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 {
            return;
        }

        // Fill background
        let bg_style = Style::default()
            .fg(self.theme.fg)
            .bg(self.theme.status_bg);

        for y in area.y..area.y + area.height {
            for x in area.x..area.x + area.width {
                buf[(x, y)].set_style(bg_style);
            }
        }

        // Build keybinding hints line
        let mut spans = Vec::new();
        for (i, (key, desc)) in self.keybindings.iter().enumerate() {
            if i > 0 {
                spans.push(Span::styled("  ", bg_style));
            }
            spans.push(Span::styled(
                format!(" {} ", key),
                Style::default()
                    .fg(self.theme.bg)
                    .bg(self.theme.accent),
            ));
            spans.push(Span::styled(
                format!(" {} ", desc),
                bg_style,
            ));
        }

        let line = Line::from(spans);
        buf.set_line(area.x, area.y, &line, area.width);
    }
}
