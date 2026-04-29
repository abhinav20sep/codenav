use std::collections::HashSet;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Widget};

use crate::app::ConceptTreeState;
use crate::knowledge::entities::EntityId;
use crate::ui::theme::Theme;

/// Renders the concept tree in the left pane during Learning mode.
pub struct ConceptTreeWidget<'a> {
    pub tree_state: &'a ConceptTreeState,
    pub visited_entities: &'a HashSet<EntityId>,
    pub theme: &'a Theme,
    pub focused: bool,
}

impl<'a> ConceptTreeWidget<'a> {
    pub fn render(self, area: Rect, buf: &mut Buffer) {
        let border_style = if self.focused {
            self.theme.accent_style()
        } else {
            self.theme.border_style()
        };

        let leaf_count = self.tree_state.tree.leaf_count();
        let block = Block::default()
            .title(format!(" Concepts ({}) ", leaf_count))
            .borders(Borders::ALL)
            .border_style(border_style)
            .style(self.theme.base_style());

        let inner = block.inner(area);
        block.render(area, buf);

        if inner.height == 0 || inner.width == 0 {
            return;
        }

        let visible = self.tree_state.visible_nodes();
        let visible_height = inner.height as usize;

        // Reserve last 2 lines for mini progress bar
        let tree_height = visible_height.saturating_sub(2);

        // Render tree nodes — clamp scroll to keep selected in view
        let scroll = clamp_scroll(self.tree_state.scroll_offset, self.tree_state.selected_idx, tree_height);
        for (i, idx) in (scroll..).take(tree_height).enumerate() {
            if idx >= visible.len() {
                break;
            }

            let (node_id, depth) = visible[idx];
            let node = match self.tree_state.tree.node(node_id) {
                Some(n) => n,
                None => continue,
            };

            let is_selected = idx == self.tree_state.selected_idx;
            let is_current = node_id == self.tree_state.current_node;

            // Indent
            let indent_width = (depth * 2).min(inner.width as usize / 2);
            let indent = " ".repeat(indent_width);

            // Expand/collapse indicator
            let expand_char = if node.children.is_empty() {
                " "
            } else if self.tree_state.expanded.contains(&node_id) {
                "▼"
            } else {
                "▶"
            };

            // Status icon based on entity completion
            let (status_icon, status_style) = if is_current
                && node_id != self.tree_state.tree.root_id
            {
                ("● ", Style::default().fg(self.theme.concept_current))
            } else if self.is_node_completed(node) {
                ("✓ ", Style::default().fg(self.theme.concept_done))
            } else {
                ("○ ", Style::default().fg(self.theme.concept_pending))
            };

            // Node name
            let name = &node.name;
            let entity_count = if !node.entity_ids.is_empty() {
                format!(" ({})", node.entity_ids.len())
            } else {
                String::new()
            };

            let name_style = if is_selected {
                self.theme
                    .selected_style()
                    .add_modifier(Modifier::BOLD)
            } else if is_current {
                self.theme
                    .base_style()
                    .add_modifier(Modifier::BOLD)
            } else {
                self.theme.base_style()
            };

            // Build the line, truncating to fit
            let line = Line::from(vec![
                Span::raw(indent),
                Span::styled(expand_char, self.theme.dim_style()),
                Span::styled(status_icon, status_style),
                Span::styled(name.as_str(), name_style),
                Span::styled(entity_count, self.theme.dim_style()),
            ]);

            let y = inner.y + i as u16;
            if y < inner.y + inner.height {
                // Fill selection background if selected
                if is_selected {
                    for x in inner.x..inner.x + inner.width {
                        buf[(x, y)].set_style(self.theme.selected_style());
                    }
                }
                buf.set_line(inner.x, y, &line, inner.width);
            }
        }

        // Mini progress bar at bottom
        self.render_progress_bar(inner, buf);
    }

    fn is_node_completed(&self, node: &crate::knowledge::concept_tree::ConceptNode) -> bool {
        if node.entity_ids.is_empty() {
            return false;
        }
        node.entity_ids
            .iter()
            .all(|id| self.visited_entities.contains(id))
    }

    fn render_progress_bar(&self, area: Rect, buf: &mut Buffer) {
        if area.height < 3 {
            return;
        }

        let bar_y = area.y + area.height - 2;
        let sep_y = bar_y;
        let progress_y = bar_y + 1;

        // Separator
        let sep = Line::from(Span::styled(
            "─".repeat(area.width as usize),
            self.theme.border_style(),
        ));
        buf.set_line(area.x, sep_y, &sep, area.width);

        // Count completed leaf nodes
        let total_leaves = self
            .tree_state
            .tree
            .nodes
            .iter()
            .filter(|n| n.children.is_empty() && !n.entity_ids.is_empty())
            .count();
        let completed_leaves = self
            .tree_state
            .tree
            .nodes
            .iter()
            .filter(|n| {
                n.children.is_empty()
                    && !n.entity_ids.is_empty()
                    && n.entity_ids
                        .iter()
                        .all(|id| self.visited_entities.contains(id))
            })
            .count();

        let bar_width = 10usize.min(area.width as usize - 8);
        let filled = if total_leaves > 0 {
            (completed_leaves * bar_width) / total_leaves
        } else {
            0
        };
        let empty = bar_width - filled;
        let pct = if total_leaves > 0 {
            (completed_leaves * 100) / total_leaves
        } else {
            0
        };

        let progress_line = Line::from(vec![
            Span::styled(
                format!("{}%", pct),
                self.theme.accent_style(),
            ),
            Span::raw(" "),
            Span::styled(
                "█".repeat(filled),
                self.theme.accent_style(),
            ),
            Span::styled(
                "░".repeat(empty),
                self.theme.dim_style(),
            ),
        ]);

        if progress_y < area.y + area.height {
            buf.set_line(area.x, progress_y, &progress_line, area.width);
        }
    }
}

/// Clamp scroll offset so that `selected_idx` is always within the visible window.
fn clamp_scroll(scroll: usize, selected: usize, visible_height: usize) -> usize {
    if visible_height == 0 {
        return 0;
    }
    if selected < scroll {
        selected
    } else if selected >= scroll + visible_height {
        selected - visible_height + 1
    } else {
        scroll
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clamp_scroll_in_view() {
        // Selected item 3 is within window [2..7), no adjustment needed
        assert_eq!(clamp_scroll(2, 3, 5), 2);
    }

    #[test]
    fn test_clamp_scroll_above_window() {
        // Selected item 1, but window starts at 5 — scroll up
        assert_eq!(clamp_scroll(5, 1, 5), 1);
    }

    #[test]
    fn test_clamp_scroll_below_window() {
        // Selected item 10, window is [0..5) — scroll down
        assert_eq!(clamp_scroll(0, 10, 5), 6); // 10 - 5 + 1 = 6
    }

    #[test]
    fn test_clamp_scroll_at_top_boundary() {
        assert_eq!(clamp_scroll(3, 3, 5), 3); // exactly at top
    }

    #[test]
    fn test_clamp_scroll_at_bottom_boundary() {
        assert_eq!(clamp_scroll(3, 7, 5), 3); // exactly at bottom (3+5-1=7)
    }

    #[test]
    fn test_clamp_scroll_one_past_bottom() {
        assert_eq!(clamp_scroll(3, 8, 5), 4); // one past bottom
    }

    #[test]
    fn test_clamp_scroll_zero_height() {
        assert_eq!(clamp_scroll(5, 3, 0), 0);
    }

    #[test]
    fn test_clamp_scroll_height_one() {
        // Only 1 item visible — always shows selected
        assert_eq!(clamp_scroll(0, 5, 1), 5);
        assert_eq!(clamp_scroll(5, 5, 1), 5);
        assert_eq!(clamp_scroll(10, 5, 1), 5);
    }

    #[test]
    fn test_clamp_scroll_selected_zero() {
        assert_eq!(clamp_scroll(0, 0, 5), 0);
        assert_eq!(clamp_scroll(5, 0, 5), 0); // scroll snaps to 0
    }
}
