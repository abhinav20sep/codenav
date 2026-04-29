use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};

use crate::ui::theme::Theme;

/// Renders dual progress bars: concept progress + overall progress.
pub struct ProgressBarWidget<'a> {
    pub concept_name: Option<&'a str>,
    pub concept_progress: (usize, usize),  // (done, total)
    pub overall_progress: (usize, usize),  // (done, total)
    pub theme: &'a Theme,
}

impl<'a> ProgressBarWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        if area.height == 0 {
            return;
        }

        // First line: concept progress
        let concept_line = self.build_progress_line(
            self.concept_name.unwrap_or("No concept"),
            self.concept_progress.0,
            self.concept_progress.1,
        );
        buf.set_line(area.x, area.y, &concept_line, area.width);

        // Second line: overall progress
        if area.height >= 2 {
            let overall_line = self.build_progress_line(
                "Overall",
                self.overall_progress.0,
                self.overall_progress.1,
            );
            buf.set_line(area.x, area.y + 1, &overall_line, area.width);
        }
    }

    fn build_progress_line(&self, label: &str, done: usize, total: usize) -> Line<'_> {
        let bar_width = 15;
        let filled = if total > 0 {
            (done * bar_width) / total
        } else {
            0
        };
        let empty = bar_width - filled;

        let bar = format!(
            "{}{}",
            "█".repeat(filled),
            "░".repeat(empty),
        );

        Line::from(vec![
            Span::styled(format!("{}: ", label), self.theme.dim_style()),
            Span::styled(bar, self.theme.accent_style()),
            Span::styled(
                format!(" {}/{}", done, total),
                self.theme.base_style(),
            ),
        ])
    }
}
