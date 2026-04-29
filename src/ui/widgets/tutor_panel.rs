use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};

use crate::app::{ConversationMessage, InputMode};
use crate::knowledge::entities::Entity;
use crate::ui::theme::Theme;

/// Right-side panel. In FreeBrowse: shows symbol info.
/// In Learning mode: shows concept explanation, flows, and diagram.
pub struct TutorPanelWidget<'a> {
    pub selected_symbol: Option<&'a Entity>,
    pub callers: &'a [String],
    pub callees: &'a [String],
    pub theme: &'a Theme,
    pub focused: bool,
    // Learning mode content
    pub concept_name: Option<&'a str>,
    pub concept_description: Option<&'a str>,
    pub flow_lines: &'a [String],
    pub ascii_diagram: &'a [String],
    pub scroll_offset: usize,
    pub scroll_to_bottom: bool,
    pub is_learning_mode: bool,
    // Conversation
    pub conversation: &'a [ConversationMessage],
    pub input_mode: InputMode,
    pub input_buffer: &'a str,
    pub input_cursor: usize,
    pub ai_loading: bool,
}

impl<'a> TutorPanelWidget<'a> {
    /// Render content directly into the given area without drawing a border.
    /// Used by the fullscreen overlay which provides its own border.
    pub fn render_content_only(self, area: Rect, buf: &mut Buffer) {
        if self.is_learning_mode {
            self.render_learning_content(area, buf);
        } else {
            match self.selected_symbol {
                None => {
                    let msg = Line::from(Span::styled(
                        "Select a file to begin",
                        self.theme.dim_style(),
                    ));
                    let y = area.y + area.height / 2;
                    let x = area.x + (area.width.saturating_sub(22)) / 2;
                    buf.set_line(x, y, &msg, area.width);
                }
                Some(entity) => {
                    self.render_symbol_info(entity, area, buf);
                }
            }
        }
    }

    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let border_style = if self.focused {
            self.theme.accent_style()
        } else {
            self.theme.border_style()
        };

        let title = if self.is_learning_mode {
            " Tutor (Learning) "
        } else {
            " Tutor "
        };

        let block = Block::default()
            .title(title)
            .borders(Borders::ALL)
            .border_style(border_style)
            .style(self.theme.base_style());

        let inner = block.inner(area);
        block.render(area, buf);

        if self.is_learning_mode {
            self.render_learning_content(inner, buf);
        } else {
            match self.selected_symbol {
                None => {
                    let msg = Line::from(Span::styled(
                        "Select a file to begin",
                        self.theme.dim_style(),
                    ));
                    let y = inner.y + inner.height / 2;
                    let x = inner.x + (inner.width.saturating_sub(22)) / 2;
                    buf.set_line(x, y, &msg, inner.width);
                }
                Some(entity) => {
                    self.render_symbol_info(entity, inner, buf);
                }
            }
        }
    }

    fn render_learning_content(&self, area: Rect, buf: &mut Buffer) {
        // Build all content lines first, then render with scroll offset
        let mut content_lines: Vec<Line<'_>> = Vec::new();

        // Concept name (bold, accent)
        if let Some(name) = self.concept_name {
            content_lines.push(Line::from(Span::styled(
                name,
                self.theme
                    .accent_style()
                    .add_modifier(Modifier::BOLD),
            )));
            content_lines.push(Line::from(""));
        }

        // Description (word-wrapped)
        if let Some(desc) = self.concept_description {
            let max_width = area.width.saturating_sub(2) as usize;
            for raw_line in desc.lines() {
                for wrapped in wrap_text(raw_line, max_width) {
                    content_lines.push(Line::from(Span::styled(
                        wrapped,
                        self.theme.base_style(),
                    )));
                }
            }
            content_lines.push(Line::from(""));
        }

        // Sync flows section
        if !self.flow_lines.is_empty() {
            content_lines.push(Line::from(Span::styled(
                "─── Sync Flows ────",
                self.theme.border_style(),
            )));
            for line in self.flow_lines {
                content_lines.push(Line::from(Span::styled(
                    line.as_str(),
                    self.theme.base_style(),
                )));
            }
            content_lines.push(Line::from(""));
        }

        // ASCII diagram section
        if !self.ascii_diagram.is_empty() {
            content_lines.push(Line::from(Span::styled(
                "─── Diagram ───────",
                self.theme.border_style(),
            )));
            for line in self.ascii_diagram {
                content_lines.push(Line::from(Span::styled(
                    line.as_str(),
                    self.theme.dim_style(),
                )));
            }
        }

        // Conversation section
        if !self.conversation.is_empty() {
            content_lines.push(Line::from(Span::styled(
                "─── Conversation ──",
                self.theme.border_style(),
            )));
            for msg in self.conversation {
                let (prefix, style) = if msg.role == "user" {
                    ("You: ", self.theme.accent_style())
                } else {
                    ("AI: ", self.theme.base_style())
                };
                // Word-wrap long messages
                let max_width = area.width.saturating_sub(4) as usize;
                let text = format!("{}{}", prefix, msg.content);
                for line in wrap_text(&text, max_width) {
                    content_lines.push(Line::from(Span::styled(line, style)));
                }
                content_lines.push(Line::from(""));
            }
        }

        // AI loading indicator
        if self.ai_loading {
            content_lines.push(Line::from(Span::styled(
                "Thinking...",
                self.theme.spotlight_style(),
            )));
        }

        // No content at all
        if content_lines.is_empty() {
            content_lines.push(Line::from(Span::styled(
                "Select a concept to explore",
                self.theme.dim_style(),
            )));
        }

        // Compute input area height dynamically
        let input_height: u16 = if !self.is_learning_mode {
            0
        } else if self.input_mode == InputMode::Editing {
            // Wrap the input buffer to determine how many lines it needs (char-based)
            let w = area.width as usize;
            let prompt_len = 2; // "> "
            let text_width = w.saturating_sub(prompt_len).max(1);
            let char_count = self.input_buffer.chars().count();
            let wrapped_count = (char_count / text_width) + 1;
            let max_input_lines: u16 = 5;
            let lines_needed = (wrapped_count as u16).clamp(1, max_input_lines);
            lines_needed + 1 // +1 for separator
        } else {
            2 // separator + hint line
        };

        let content_area_height = area.height.saturating_sub(input_height) as usize;
        let total_lines = content_lines.len();
        let max_scroll = total_lines.saturating_sub(content_area_height);
        let scroll = if self.scroll_to_bottom {
            max_scroll
        } else {
            self.scroll_offset.min(max_scroll)
        };

        for (i, line) in content_lines.iter().skip(scroll).take(content_area_height).enumerate() {
            let y = area.y + i as u16;
            if y < area.y + area.height.saturating_sub(input_height) {
                buf.set_line(area.x, y, line, area.width);
            }
        }

        // Scroll indicator if content overflows
        if total_lines > content_area_height {
            let indicator = format!(
                " [{}/{}] ",
                scroll + 1,
                total_lines.saturating_sub(content_area_height) + 1
            );
            let ind_y = area.y + content_area_height.saturating_sub(1) as u16;
            let x = area.x + area.width.saturating_sub(indicator.len() as u16);
            if ind_y < area.y + area.height {
                let line = Line::from(Span::styled(indicator, self.theme.dim_style()));
                buf.set_line(x, ind_y, &line, area.width);
            }
        }

        // Input field at bottom
        if self.is_learning_mode && area.height >= 3 {
            let sep_y = area.y + area.height - input_height;
            // Separator
            let sep = Line::from(Span::styled(
                "\u{2500}".repeat(area.width as usize),
                self.theme.border_style(),
            ));
            buf.set_line(area.x, sep_y, &sep, area.width);

            match self.input_mode {
                InputMode::Normal => {
                    let input_line_y = area.y + area.height - 1;
                    if self.focused {
                        let hint = Line::from(vec![
                            Span::styled(
                                " i ",
                                Style::default()
                                    .fg(self.theme.bg)
                                    .bg(self.theme.accent),
                            ),
                            Span::styled(
                                " Type here to ask AI...",
                                self.theme.accent_style(),
                            ),
                        ]);
                        buf.set_line(area.x, input_line_y, &hint, area.width);
                    } else {
                        let hint = Line::from(Span::styled(
                            "[i] Ask a question...",
                            self.theme.dim_style(),
                        ));
                        buf.set_line(area.x, input_line_y, &hint, area.width);
                    }
                }
                InputMode::Editing => {
                    let prompt = "> ";
                    let prompt_len = prompt.len();
                    let text_width = (area.width as usize).saturating_sub(prompt_len).max(1);

                    // Work with chars (not bytes) for correct cursor tracking
                    let chars: Vec<char> = self.input_buffer.chars().collect();
                    let total_chars = chars.len();
                    let cursor = self.input_cursor.min(total_chars);

                    // Wrap into lines of text_width chars each
                    let mut wrapped_lines: Vec<String> = Vec::new();
                    let mut pos = 0;
                    while pos < total_chars {
                        let end = (pos + text_width).min(total_chars);
                        let line: String = chars[pos..end].iter().collect();
                        wrapped_lines.push(line);
                        pos = end;
                    }
                    if wrapped_lines.is_empty() {
                        wrapped_lines.push(String::new());
                    }

                    // Find which wrapped line the cursor is on
                    let cursor_line_idx = if text_width > 0 { cursor / text_width } else { 0 };
                    let cursor_col = if text_width > 0 { cursor % text_width } else { 0 };

                    let max_input_lines = (input_height - 1) as usize; // minus separator
                    let first_input_y = sep_y + 1;

                    // If cursor is past visible lines, scroll the input view
                    let input_scroll = if cursor_line_idx >= max_input_lines {
                        cursor_line_idx - max_input_lines + 1
                    } else {
                        0
                    };

                    let cursor_style = Style::default()
                        .fg(self.theme.bg)
                        .bg(self.theme.spotlight);

                    for (vi, li) in (input_scroll..wrapped_lines.len())
                        .take(max_input_lines)
                        .enumerate()
                    {
                        let y = first_input_y + vi as u16;
                        if y >= area.y + area.height {
                            break;
                        }

                        let line_text = &wrapped_lines[li];
                        let pfx = if li == 0 { prompt } else { "  " };

                        if li == cursor_line_idx {
                            // This line has the cursor — split at char position
                            let line_chars: Vec<char> = line_text.chars().collect();
                            let col = cursor_col.min(line_chars.len());
                            let before: String = line_chars[..col].iter().collect();
                            let cursor_char = if col < line_chars.len() {
                                line_chars[col].to_string()
                            } else {
                                " ".to_string()
                            };
                            let rest: String = if col + 1 < line_chars.len() {
                                line_chars[col + 1..].iter().collect()
                            } else {
                                String::new()
                            };
                            let spans = vec![
                                Span::styled(pfx, self.theme.accent_style()),
                                Span::styled(before, self.theme.base_style()),
                                Span::styled(cursor_char, cursor_style),
                                Span::styled(rest, self.theme.base_style()),
                            ];
                            buf.set_line(area.x, y, &Line::from(spans), area.width);
                        } else {
                            let spans = vec![
                                Span::styled(pfx, self.theme.accent_style()),
                                Span::styled(line_text.clone(), self.theme.base_style()),
                            ];
                            buf.set_line(area.x, y, &Line::from(spans), area.width);
                        }
                    }
                }
            }
        }
    }

    fn render_symbol_info(&self, entity: &Entity, area: Rect, buf: &mut Buffer) {
        let mut y = area.y;
        let max_y = area.y + area.height;

        // Symbol name and kind
        let kind_str = format!("{}", entity.symbol.kind);
        let header = Line::from(vec![
            Span::styled(format!("{} ", kind_str), self.theme.accent_style()),
            Span::styled(
                &entity.symbol.name,
                self.theme.base_style().add_modifier(Modifier::BOLD),
            ),
        ]);
        buf.set_line(area.x, y, &header, area.width);
        y += 1;

        // File location
        if y < max_y {
            let loc = format!(
                "{}:{}",
                entity
                    .symbol
                    .file_path
                    .file_name()
                    .map(|f| f.to_string_lossy())
                    .unwrap_or_default(),
                entity.symbol.line_start
            );
            let line = Line::from(Span::styled(loc, self.theme.dim_style()));
            buf.set_line(area.x, y, &line, area.width);
            y += 1;
        }

        // Separator
        if y < max_y {
            let sep = Line::from(Span::styled(
                "─".repeat(area.width as usize),
                self.theme.border_style(),
            ));
            buf.set_line(area.x, y, &sep, area.width);
            y += 1;
        }

        // Docstring
        if let Some(ref doc) = entity.symbol.docstring {
            if y < max_y {
                y += 1; // blank line
            }
            for doc_line in doc.lines() {
                if y >= max_y {
                    break;
                }
                let line = Line::from(Span::styled(doc_line, self.theme.base_style()));
                buf.set_line(area.x, y, &line, area.width);
                y += 1;
            }
        }

        // Call graph section
        if y + 1 < max_y {
            y += 1; // blank
            let sep = Line::from(Span::styled(
                "─".repeat(area.width as usize),
                self.theme.border_style(),
            ));
            buf.set_line(area.x, y, &sep, area.width);
            y += 1;
        }

        if !self.callers.is_empty() && y < max_y {
            let header = Line::from(Span::styled("Called by:", self.theme.accent_style()));
            buf.set_line(area.x, y, &header, area.width);
            y += 1;

            for caller in self.callers {
                if y >= max_y {
                    break;
                }
                let line = Line::from(vec![
                    Span::styled("  ", self.theme.base_style()),
                    Span::styled(format!("{}()", caller), self.theme.base_style()),
                ]);
                buf.set_line(area.x, y, &line, area.width);
                y += 1;
            }
        }

        if !self.callees.is_empty() && y < max_y {
            if !self.callers.is_empty() {
                y += 1;
            }
            let header = Line::from(Span::styled("Calls:", self.theme.accent_style()));
            buf.set_line(area.x, y, &header, area.width);
            y += 1;

            for callee in self.callees {
                if y >= max_y {
                    break;
                }
                let line = Line::from(vec![
                    Span::styled("  ", self.theme.base_style()),
                    Span::styled(format!("{}()", callee), self.theme.base_style()),
                ]);
                buf.set_line(area.x, y, &line, area.width);
                y += 1;
            }
        }

        // Mode hint
        if y + 2 < max_y {
            y = max_y - 2;
            let sep = Line::from(Span::styled(
                "\u{2500}".repeat(area.width as usize),
                self.theme.border_style(),
            ));
            buf.set_line(area.x, y, &sep, area.width);
            y += 1;
            if self.focused {
                let notice = Line::from(vec![
                    Span::styled(
                        " L ",
                        Style::default()
                            .fg(self.theme.bg)
                            .bg(self.theme.accent),
                    ),
                    Span::styled(
                        " Learning Mode (AI chat)",
                        self.theme.accent_style(),
                    ),
                ]);
                buf.set_line(area.x, y, &notice, area.width);
            } else {
                let notice = Line::from(Span::styled(
                    "Press L for Learning Mode",
                    self.theme.dim_style(),
                ));
                buf.set_line(area.x, y, &notice, area.width);
            }
        }
    }
}

/// Simple word-wrap for text at a given width.
fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    if max_width == 0 {
        return vec![text.to_string()];
    }

    let mut lines = Vec::new();
    for line in text.lines() {
        if line.len() <= max_width {
            lines.push(line.to_string());
        } else {
            // Word-wrap
            let mut current = String::new();
            for word in line.split_whitespace() {
                if current.is_empty() {
                    current = word.to_string();
                } else if current.len() + 1 + word.len() <= max_width {
                    current.push(' ');
                    current.push_str(word);
                } else {
                    lines.push(current);
                    current = word.to_string();
                }
            }
            if !current.is_empty() {
                lines.push(current);
            }
        }
    }

    if lines.is_empty() {
        lines.push(String::new());
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_wrap_text_short_line() {
        let result = wrap_text("hello world", 20);
        assert_eq!(result, vec!["hello world"]);
    }

    #[test]
    fn test_wrap_text_exact_width() {
        let result = wrap_text("hello", 5);
        assert_eq!(result, vec!["hello"]);
    }

    #[test]
    fn test_wrap_text_needs_wrap() {
        let result = wrap_text("hello world foo bar", 10);
        assert_eq!(result, vec!["hello", "world foo", "bar"]);
    }

    #[test]
    fn test_wrap_text_single_long_word() {
        let result = wrap_text("superlongword", 5);
        // Word exceeds max_width but can't be split — goes on its own line
        assert_eq!(result, vec!["superlongword"]);
    }

    #[test]
    fn test_wrap_text_multiline_input() {
        let result = wrap_text("line one\nline two", 20);
        assert_eq!(result, vec!["line one", "line two"]);
    }

    #[test]
    fn test_wrap_text_multiline_with_wrapping() {
        let result = wrap_text("short\nthis line is quite long and needs wrapping", 15);
        assert_eq!(result, vec!["short", "this line is", "quite long and", "needs wrapping"]);
    }

    #[test]
    fn test_wrap_text_empty() {
        let result = wrap_text("", 10);
        assert_eq!(result, vec![""]);
    }

    #[test]
    fn test_wrap_text_zero_width() {
        let result = wrap_text("hello world", 0);
        assert_eq!(result, vec!["hello world"]);
    }

    #[test]
    fn test_wrap_text_width_one() {
        let result = wrap_text("a b c", 1);
        assert_eq!(result, vec!["a", "b", "c"]);
    }

    #[test]
    fn test_wrap_text_trailing_newline() {
        // Rust's str::lines() does NOT produce a trailing empty string for "hello\n"
        let result = wrap_text("hello\n", 20);
        assert_eq!(result, vec!["hello"]);
    }
}
