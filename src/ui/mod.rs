pub mod layout;
pub mod theme;
pub mod widgets;

use ratatui::Frame;
use ratatui::widgets::{Block, Borders, Clear, Widget};

use crate::app::{AppMode, AppState, FocusPane};
use layout::build_layout;
use widgets::breadcrumb::BreadcrumbWidget;
use widgets::code_view::CodeViewWidget;
use widgets::concept_map::ConceptMapWidget;
use widgets::concept_tree::ConceptTreeWidget;
use widgets::file_tree::FileTreeWidget;
use widgets::progress_bar::ProgressBarWidget;
use widgets::status_bar::StatusBarWidget;
use widgets::settings_panel::SettingsPanelWidget;
use widgets::tutor_panel::TutorPanelWidget;

pub fn draw(frame: &mut Frame, state: &AppState) {
    let layout = build_layout(frame.area(), state.mode);

    // Clear with base style
    let base_style = state.theme.base_style();
    for y in frame.area().y..frame.area().y + frame.area().height {
        for x in frame.area().x..frame.area().x + frame.area().width {
            frame.buffer_mut()[(x, y)].set_style(base_style);
        }
    }

    // Top bar: breadcrumb + mode
    BreadcrumbWidget {
        parts: &state.breadcrumb,
        mode_name: state.mode_name(),
        theme: &state.theme,
    }
    .render(layout.top_bar, frame.buffer_mut());

    // Left pane depends on mode
    match state.mode {
        AppMode::FreeBrowse => {
            // File tree (navigator left-top)
            FileTreeWidget {
                state: &state.file_tree_state,
                theme: &state.theme,
                focused: state.focus == FocusPane::FileTree,
            }
            .render(layout.navigator_file_tree, frame.buffer_mut());

            // Concept map (navigator left-bottom)
            ConceptMapWidget {
                concepts: &state.concepts,
                state: &state.concept_map_state,
                completed_concepts: state.progress.concepts_completed,
                theme: &state.theme,
                focused: false,
            }
            .render(layout.navigator_concept_map, frame.buffer_mut());
        }
        AppMode::Learning => {
            // Concept tree (full left pane)
            if let Some(ref ct_state) = state.concept_tree_state {
                ConceptTreeWidget {
                    tree_state: ct_state,
                    visited_entities: &state.visited_entities,
                    theme: &state.theme,
                    focused: state.focus == FocusPane::ConceptTree,
                }
                .render(layout.navigator_file_tree, frame.buffer_mut());
            }
        }
    }

    // Code view (center)
    let file_name = state
        .current_file
        .as_ref()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().to_string());

    CodeViewWidget {
        highlighted_lines: state.highlighted_lines.as_deref(),
        state: &state.code_view_state,
        file_name: file_name.as_deref(),
        spotlight_lines: &state.spotlight_state.spotlight_lines,
        theme: &state.theme,
        focused: state.focus == FocusPane::CodeView,
    }
    .render(layout.code_view, frame.buffer_mut());

    // Tutor panel (right) — content depends on mode
    let is_learning = state.mode == AppMode::Learning;

    // ASCII diagram is only shown when explicitly requested (m key opens
    // mermaid in browser). Don't clutter the tutor panel by default.
    let ascii_diagram: Vec<String> = Vec::new();

    // Render tutor panel in normal (non-fullscreen) mode inline
    if !state.tutor_fullscreen {
        TutorPanelWidget {
            selected_symbol: state.current_entity(),
            callers: &state.current_callers,
            callees: &state.current_callees,
            theme: &state.theme,
            focused: state.focus == FocusPane::TutorPanel,
            concept_name: state.tutor_concept_name.as_deref(),
            concept_description: state.tutor_description.as_deref(),
            flow_lines: &state.tutor_flow_lines,
            ascii_diagram: &ascii_diagram,
            scroll_offset: state.tutor_scroll_offset,
            scroll_to_bottom: state.tutor_scroll_to_bottom,
            is_learning_mode: is_learning,
            conversation: &state.conversation,
            input_mode: state.input_mode,
            input_buffer: &state.input_buffer,
            input_cursor: state.input_cursor,
            ai_loading: state.ai_loading,
        }
        .render(layout.tutor_panel, frame.buffer_mut());
    }

    // Bottom bar: split into status (keybindings) and progress
    let bottom = layout.bottom_bar;
    if bottom.height >= 2 {
        let status_area = ratatui::layout::Rect {
            x: bottom.x,
            y: bottom.y,
            width: bottom.width,
            height: 1,
        };
        let progress_area = ratatui::layout::Rect {
            x: bottom.x,
            y: bottom.y + 1,
            width: bottom.width,
            height: 1,
        };

        StatusBarWidget {
            keybindings: &state.keybindings(),
            theme: &state.theme,
        }
        .render(status_area, frame.buffer_mut());

        // In learning mode, show current concept name in progress bar
        let concept_name = if is_learning {
            state.tutor_concept_name.as_deref()
        } else {
            state.concepts.first().map(|c| c.name.as_str())
        };

        ProgressBarWidget {
            concept_name,
            concept_progress: (
                state.progress.concepts_completed,
                state.progress.concepts_total,
            ),
            overall_progress: (
                state.progress.entities_visited,
                state.progress.entities_total,
            ),
            theme: &state.theme,
        }
        .render(progress_area, frame.buffer_mut());
    }

    // Fullscreen tutor overlay (rendered on top of all panes)
    if state.tutor_fullscreen {
        let full = frame.area();
        // Inset by 2 cells on each side so the user sees it's an overlay
        let inset = 2u16;
        let overlay = ratatui::layout::Rect {
            x: full.x + inset,
            y: full.y + inset,
            width: full.width.saturating_sub(inset * 2),
            height: full.height.saturating_sub(inset * 2),
        };

        if overlay.width > 4 && overlay.height > 4 {
            // Clear the area behind the overlay
            Clear.render(overlay, frame.buffer_mut());

            // Draw a bordered block with the base background
            let overlay_block = Block::default()
                .title(" Tutor (Fullscreen) ")
                .borders(Borders::ALL)
                .border_style(state.theme.accent_style())
                .style(state.theme.base_style());
            let inner = overlay_block.inner(overlay);
            overlay_block.render(overlay, frame.buffer_mut());

            // Render the tutor panel content inside the overlay
            // We create a borderless tutor widget and render directly into `inner`
            // since the overlay block already provides the border.
            TutorPanelWidget {
                selected_symbol: state.current_entity(),
                callers: &state.current_callers,
                callees: &state.current_callees,
                theme: &state.theme,
                focused: true,
                concept_name: state.tutor_concept_name.as_deref(),
                concept_description: state.tutor_description.as_deref(),
                flow_lines: &state.tutor_flow_lines,
                ascii_diagram: &ascii_diagram,
                scroll_offset: state.tutor_scroll_offset,
                scroll_to_bottom: state.tutor_scroll_to_bottom,
                is_learning_mode: is_learning,
                conversation: &state.conversation,
                input_mode: state.input_mode,
                input_buffer: &state.input_buffer,
                input_cursor: state.input_cursor,
                ai_loading: state.ai_loading,
            }
            .render_content_only(inner, frame.buffer_mut());
        }
    }

    // Settings overlay (rendered last, on top of everything)
    if let Some(ref settings) = state.settings_state {
        let has_config_key = !state.config.ai.api_key.is_empty();
        let has_env_key = settings.provider.env_var_name()
            .map(|var| std::env::var(var).is_ok())
            .unwrap_or(false);

        SettingsPanelWidget {
            settings,
            theme: &state.theme,
            has_config_key,
            has_env_key,
        }
        .render(frame.area(), frame.buffer_mut());
    }
}
