use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Widget};

use crate::app::{SettingsField, SettingsState};
use crate::ui::theme::Theme;

/// Centered overlay panel for editing AI provider settings.
pub struct SettingsPanelWidget<'a> {
    pub settings: &'a SettingsState,
    pub theme: &'a Theme,
    /// Whether the config file has an API key set.
    pub has_config_key: bool,
    /// Whether the environment variable for the current provider is set.
    pub has_env_key: bool,
}

impl<'a> SettingsPanelWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let width: u16 = 54.min(area.width.saturating_sub(4));
        let height: u16 = 14.min(area.height.saturating_sub(2));

        if width < 20 || height < 8 {
            return; // Too small to render
        }

        let x = area.x + (area.width.saturating_sub(width)) / 2;
        let y = area.y + (area.height.saturating_sub(height)) / 2;
        let popup_area = Rect::new(x, y, width, height);

        // Clear the area behind the popup
        Clear.render(popup_area, buf);

        // Fill with base style
        for row in popup_area.y..popup_area.y + popup_area.height {
            for col in popup_area.x..popup_area.x + popup_area.width {
                buf[(col, row)].set_style(self.theme.base_style());
            }
        }

        let block = Block::default()
            .title(" Settings ")
            .borders(Borders::ALL)
            .border_style(self.theme.accent_style())
            .style(self.theme.base_style());

        let inner = block.inner(popup_area);
        block.render(popup_area, buf);

        let mut row = inner.y;
        let w = inner.width as usize;

        // Provider row
        self.render_field_row(
            buf, inner.x, &mut row, w,
            SettingsField::Provider,
            "Provider",
            &format!("< {} >", self.settings.provider),
            false,
        );

        // Model row
        let model_display = if self.settings.editing && self.settings.selected_field == SettingsField::Model {
            None // Will render edit buffer below
        } else {
            Some(self.settings.model.as_str())
        };
        self.render_field_row(
            buf, inner.x, &mut row, w,
            SettingsField::Model,
            "Model",
            model_display.unwrap_or(""),
            self.settings.editing && self.settings.selected_field == SettingsField::Model,
        );
        if self.settings.editing && self.settings.selected_field == SettingsField::Model {
            self.render_edit_line(buf, inner.x, row.saturating_sub(1), w);
        }

        // Base URL row
        let url_display = if self.settings.editing && self.settings.selected_field == SettingsField::BaseUrl {
            None
        } else {
            Some(self.settings.base_url.as_str())
        };
        self.render_field_row(
            buf, inner.x, &mut row, w,
            SettingsField::BaseUrl,
            "Base URL",
            url_display.unwrap_or(""),
            self.settings.editing && self.settings.selected_field == SettingsField::BaseUrl,
        );
        if self.settings.editing && self.settings.selected_field == SettingsField::BaseUrl {
            self.render_edit_line(buf, inner.x, row.saturating_sub(1), w);
        }

        // Blank line
        row += 1;

        // API Key status (read-only)
        if row < inner.y + inner.height {
            let status_text = if self.has_config_key {
                "Set (config file)"
            } else if self.has_env_key {
                "Detected (environment)"
            } else {
                "Not set"
            };
            let status_style = if self.has_config_key || self.has_env_key {
                Style::default().fg(self.theme.concept_done) // green
            } else {
                Style::default().fg(self.theme.spotlight) // yellow warning
            };
            let line = Line::from(vec![
                Span::styled("  API Key: ", self.theme.dim_style()),
                Span::styled(status_text, status_style),
            ]);
            buf.set_line(inner.x, row, &line, inner.width);
            row += 1;
        }

        // Separator
        if row < inner.y + inner.height {
            let sep = Line::from(Span::styled(
                "\u{2500}".repeat(w),
                self.theme.border_style(),
            ));
            buf.set_line(inner.x, row, &sep, inner.width);
            row += 1;
        }

        // Help line
        if row < inner.y + inner.height {
            let help = if self.settings.editing {
                Line::from(vec![
                    Span::styled(" Enter ", Style::default().fg(self.theme.bg).bg(self.theme.accent)),
                    Span::styled(" Commit  ", self.theme.dim_style()),
                    Span::styled(" Esc ", Style::default().fg(self.theme.bg).bg(self.theme.accent)),
                    Span::styled(" Discard", self.theme.dim_style()),
                ])
            } else {
                Line::from(vec![
                    Span::styled(" s ", Style::default().fg(self.theme.bg).bg(self.theme.accent)),
                    Span::styled(" Save  ", self.theme.dim_style()),
                    Span::styled(" Esc ", Style::default().fg(self.theme.bg).bg(self.theme.accent)),
                    Span::styled(" Cancel  ", self.theme.dim_style()),
                    Span::styled(" j/k ", Style::default().fg(self.theme.bg).bg(self.theme.accent)),
                    Span::styled(" Navigate", self.theme.dim_style()),
                ])
            };
            buf.set_line(inner.x, row, &help, inner.width);
        }
    }

    fn render_field_row(
        &self,
        buf: &mut Buffer,
        x: u16,
        row: &mut u16,
        w: usize,
        field: SettingsField,
        label: &str,
        value: &str,
        is_editing: bool,
    ) {
        let max_y = buf.area().height;
        if *row >= max_y {
            return;
        }

        let selected = self.settings.selected_field == field;
        let marker = if selected { "> " } else { "  " };

        let label_style = if selected {
            self.theme.accent_style().add_modifier(Modifier::BOLD)
        } else {
            self.theme.base_style()
        };

        let value_style = if is_editing {
            self.theme.spotlight_style()
        } else if selected {
            self.theme.accent_style()
        } else {
            self.theme.dim_style()
        };

        // Truncate value to fit
        let label_part = format!("{}{}: ", marker, label);
        let max_val_len = w.saturating_sub(label_part.len());
        let display_value = if value.len() > max_val_len {
            format!("{}...", &value[..max_val_len.saturating_sub(3)])
        } else {
            value.to_string()
        };

        let line = Line::from(vec![
            Span::styled(label_part, label_style),
            Span::styled(display_value, value_style),
        ]);
        buf.set_line(x, *row, &line, w as u16);
        *row += 1;
    }

    fn render_edit_line(&self, buf: &mut Buffer, x: u16, row: u16, w: usize) {
        let max_y = buf.area().height;
        if row >= max_y {
            return;
        }

        let prefix = "  > ";
        let cursor = self.settings.edit_cursor.min(self.settings.edit_buffer.len());
        let (before, after) = self.settings.edit_buffer.split_at(cursor);

        let cursor_char = if after.is_empty() {
            " ".to_string()
        } else {
            after.chars().next().unwrap_or(' ').to_string()
        };

        let rest = if after.len() > cursor_char.len() {
            &after[cursor_char.len()..]
        } else {
            ""
        };

        // Truncate display to fit width
        let max_text = w.saturating_sub(prefix.len() + 1);
        let before_display = if before.len() > max_text {
            &before[before.len() - max_text..]
        } else {
            before
        };

        let line = Line::from(vec![
            Span::styled(prefix, self.theme.accent_style()),
            Span::styled(before_display.to_string(), self.theme.base_style()),
            Span::styled(cursor_char, self.theme.spotlight_style()),
            Span::styled(rest.to_string(), self.theme.base_style()),
        ]);
        buf.set_line(x, row, &line, w as u16);
    }
}
