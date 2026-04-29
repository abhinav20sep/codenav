use ratatui::layout::{Constraint, Direction, Layout, Rect};

use crate::app::AppMode;

/// Three-pane layout with top bar and bottom bar.
pub struct ThreePaneLayout {
    pub top_bar: Rect,
    /// File tree area (FreeBrowse) or concept tree area (Learning)
    pub navigator_file_tree: Rect,
    /// Concept map area (FreeBrowse bottom-left) — hidden in Learning mode
    pub navigator_concept_map: Rect,
    pub code_view: Rect,
    pub tutor_panel: Rect,
    pub bottom_bar: Rect,
}

pub fn build_layout(area: Rect, mode: AppMode) -> ThreePaneLayout {
    // Vertical split: top bar (2) | middle (remaining) | bottom bar (2)
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),  // Top bar (breadcrumb + mode)
            Constraint::Min(10),   // Middle content
            Constraint::Length(2), // Bottom bar (keybindings + progress)
        ])
        .split(area);

    let top_bar = vertical[0];
    let middle = vertical[1];
    let bottom_bar = vertical[2];

    // Horizontal split of middle: Navigator (20%) | Code (50%) | Tutor (30%)
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(20),
            Constraint::Percentage(50),
            Constraint::Percentage(30),
        ])
        .split(middle);

    match mode {
        AppMode::FreeBrowse => {
            // Navigator vertical split: file tree (60%) | concept map (40%)
            let navigator = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Percentage(60),
                    Constraint::Percentage(40),
                ])
                .split(horizontal[0]);

            ThreePaneLayout {
                top_bar,
                navigator_file_tree: navigator[0],
                navigator_concept_map: navigator[1],
                code_view: horizontal[1],
                tutor_panel: horizontal[2],
                bottom_bar,
            }
        }
        AppMode::Learning => {
            // In Learning mode, the entire left pane is the concept tree
            // No concept map split — concept tree takes full navigator area
            ThreePaneLayout {
                top_bar,
                navigator_file_tree: horizontal[0],
                navigator_concept_map: Rect::default(), // Hidden
                code_view: horizontal[1],
                tutor_panel: horizontal[2],
                bottom_bar,
            }
        }
    }
}
