use std::collections::HashSet;
use std::path::{Path, PathBuf};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use tokio::sync::mpsc;
use crate::analyzer::symbols::SymbolKind;
use crate::config::{Config, Provider};
use crate::events::AppEvent;
use crate::ai::diagrams::{self, DiagramCache};
use crate::ai::explain::ExplanationCache;
use crate::knowledge::concept_tree::{ConceptNodeId, ConceptTree};
use crate::knowledge::concepts::Concept;
use crate::knowledge::entities::EntityId;
use crate::knowledge::flows::FlowAnalysis;
use crate::knowledge::graph::KnowledgeGraph;
use crate::knowledge::storage::{self, Progress};
use crate::renderer::syntax::{self, HighlightedLine};
use crate::ui::theme::Theme;
use crate::ui::widgets::code_view::CodeViewState;
use crate::ui::widgets::concept_map::ConceptMapState;
use crate::ui::widgets::file_tree::FileTreeState;
use crate::ui::widgets::spotlight::SpotlightState;

/// A conversation message in the tutor panel.
#[derive(Debug, Clone)]
pub struct ConversationMessage {
    pub role: String, // "user" or "assistant"
    pub content: String,
}

/// Input mode state for the tutor panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Normal,
    Editing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppMode {
    FreeBrowse,
    Learning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusPane {
    FileTree,
    ConceptTree,
    CodeView,
    TutorPanel,
}

/// Which field is selected in the settings overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsField {
    Provider,
    Model,
    BaseUrl,
}

impl SettingsField {
    pub fn next(self) -> Self {
        match self {
            SettingsField::Provider => SettingsField::Model,
            SettingsField::Model => SettingsField::BaseUrl,
            SettingsField::BaseUrl => SettingsField::Provider,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            SettingsField::Provider => SettingsField::BaseUrl,
            SettingsField::Model => SettingsField::Provider,
            SettingsField::BaseUrl => SettingsField::Model,
        }
    }
}

/// State for the settings overlay panel.
#[derive(Debug, Clone)]
pub struct SettingsState {
    pub selected_field: SettingsField,
    pub editing: bool,
    pub provider: Provider,
    pub model: String,
    pub base_url: String,
    pub edit_buffer: String,
    pub edit_cursor: usize,
}

impl SettingsState {
    pub fn from_config(config: &Config) -> Self {
        Self {
            selected_field: SettingsField::Provider,
            editing: false,
            provider: config.ai.provider,
            model: config.ai.model.clone(),
            base_url: config.ai.base_url.clone(),
            edit_buffer: String::new(),
            edit_cursor: 0,
        }
    }
}

/// UI state for the concept tree widget in Learning mode.
pub struct ConceptTreeState {
    pub tree: ConceptTree,
    pub current_node: ConceptNodeId,
    pub expanded: HashSet<ConceptNodeId>,
    pub scroll_offset: usize,
    pub selected_idx: usize,
}

impl ConceptTreeState {
    pub fn new(tree: ConceptTree) -> Self {
        // Expand root by default
        let root_id = tree.root_id;
        let mut expanded = HashSet::new();
        expanded.insert(root_id);

        Self {
            tree,
            current_node: root_id,
            expanded,
            scroll_offset: 0,
            selected_idx: 0,
        }
    }

    /// Get the flattened list of visible nodes (respecting expanded/collapsed state).
    /// Returns (node_id, depth) pairs.
    pub fn visible_nodes(&self) -> Vec<(ConceptNodeId, usize)> {
        let mut result = Vec::new();
        self.collect_visible(self.tree.root_id, 0, &mut result);
        result
    }

    fn collect_visible(
        &self,
        node_id: ConceptNodeId,
        depth: usize,
        result: &mut Vec<(ConceptNodeId, usize)>,
    ) {
        result.push((node_id, depth));
        if self.expanded.contains(&node_id) {
            if let Some(node) = self.tree.node(node_id) {
                for &child_id in &node.children {
                    self.collect_visible(child_id, depth + 1, result);
                }
            }
        }
    }

    pub fn move_up(&mut self) {
        if self.selected_idx > 0 {
            self.selected_idx -= 1;
        }
    }

    pub fn move_down(&mut self) {
        let visible = self.visible_nodes();
        if self.selected_idx + 1 < visible.len() {
            self.selected_idx += 1;
        }
    }

    /// Expand the currently selected node.
    pub fn expand_selected(&mut self) {
        let visible = self.visible_nodes();
        if let Some(&(node_id, _)) = visible.get(self.selected_idx) {
            if let Some(node) = self.tree.node(node_id) {
                if !node.children.is_empty() {
                    self.expanded.insert(node_id);
                }
            }
        }
    }

    /// Collapse the currently selected node, or jump to parent if leaf/already collapsed.
    pub fn collapse_selected(&mut self) {
        let visible = self.visible_nodes();
        if let Some(&(node_id, _)) = visible.get(self.selected_idx) {
            if self.expanded.contains(&node_id) {
                // Node is expanded — collapse it
                self.expanded.remove(&node_id);
            } else if let Some(node) = self.tree.node(node_id) {
                // Node is collapsed or leaf — jump to parent
                if let Some(parent_id) = node.parent {
                    // Find parent in visible list
                    let visible = self.visible_nodes();
                    for (i, &(vid, _)) in visible.iter().enumerate() {
                        if vid == parent_id {
                            self.selected_idx = i;
                            break;
                        }
                    }
                }
            }
        }
    }

    /// Get the node_id of the currently selected visible node.
    pub fn selected_node_id(&self) -> Option<ConceptNodeId> {
        let visible = self.visible_nodes();
        visible.get(self.selected_idx).map(|&(id, _)| id)
    }

    /// Move to next leaf concept in full DFS pre-order (auto-expands collapsed subtrees).
    pub fn next_leaf(&mut self) {
        let all_nodes = self.tree.walk_preorder();
        // Find current position in full tree
        let current_id = self.selected_node_id();
        let current_pos = current_id
            .and_then(|id| all_nodes.iter().position(|&(nid, _)| nid == id))
            .unwrap_or(0);

        // Search forward for next leaf
        for &(node_id, _) in all_nodes.iter().skip(current_pos + 1) {
            if let Some(node) = self.tree.node(node_id) {
                if node.children.is_empty() {
                    self.expand_ancestors(node_id);
                    // Recalculate visible list and find index
                    let visible = self.visible_nodes();
                    for (i, &(vid, _)) in visible.iter().enumerate() {
                        if vid == node_id {
                            self.selected_idx = i;
                            return;
                        }
                    }
                    return;
                }
            }
        }
    }

    /// Move to previous leaf concept in full DFS pre-order (auto-expands collapsed subtrees).
    pub fn prev_leaf(&mut self) {
        let all_nodes = self.tree.walk_preorder();
        let current_id = self.selected_node_id();
        let current_pos = current_id
            .and_then(|id| all_nodes.iter().position(|&(nid, _)| nid == id))
            .unwrap_or(0);

        // Search backward for previous leaf
        for &(node_id, _) in all_nodes[..current_pos].iter().rev() {
            if let Some(node) = self.tree.node(node_id) {
                if node.children.is_empty() {
                    self.expand_ancestors(node_id);
                    let visible = self.visible_nodes();
                    for (i, &(vid, _)) in visible.iter().enumerate() {
                        if vid == node_id {
                            self.selected_idx = i;
                            return;
                        }
                    }
                    return;
                }
            }
        }
    }

    /// Expand all ancestor nodes of a given node so it becomes visible.
    fn expand_ancestors(&mut self, node_id: ConceptNodeId) {
        let mut current = node_id;
        while let Some(node) = self.tree.node(current) {
            if let Some(parent_id) = node.parent {
                self.expanded.insert(parent_id);
                current = parent_id;
            } else {
                break;
            }
        }
    }

    #[allow(dead_code)]
    pub fn ensure_visible(&mut self, visible_height: usize) {
        if self.selected_idx < self.scroll_offset {
            self.scroll_offset = self.selected_idx;
        } else if self.selected_idx >= self.scroll_offset + visible_height {
            self.scroll_offset = self.selected_idx - visible_height + 1;
        }
    }
}

pub struct AppState {
    pub mode: AppMode,
    pub project_path: PathBuf,
    pub knowledge_graph: KnowledgeGraph,
    pub concepts: Vec<Concept>,
    pub flow_analysis: Option<FlowAnalysis>,
    pub config: Config,
    pub theme: Theme,

    // UI state
    pub file_tree_state: FileTreeState,
    pub code_view_state: CodeViewState,
    pub concept_map_state: ConceptMapState,
    pub spotlight_state: SpotlightState,
    pub concept_tree_state: Option<ConceptTreeState>,
    pub focus: FocusPane,

    // Navigation
    pub current_file: Option<PathBuf>,
    pub current_file_content: Option<String>,
    pub highlighted_lines: Option<Vec<HighlightedLine>>,
    pub breadcrumb: Vec<String>,

    // Call graph info for current symbol
    pub current_callers: Vec<String>,
    pub current_callees: Vec<String>,
    pub current_entity_idx: Option<usize>, // SymbolId of selected entity

    // Tutor panel content for learning mode
    pub tutor_concept_name: Option<String>,
    pub tutor_description: Option<String>,
    pub tutor_flow_lines: Vec<String>,
    pub tutor_scroll_offset: usize,
    pub tutor_scroll_to_bottom: bool,
    pub tutor_fullscreen: bool,

    // Conversation state
    pub conversation: Vec<ConversationMessage>,
    pub input_mode: InputMode,
    pub input_buffer: String,
    pub input_cursor: usize,
    pub ai_response_rx: Option<mpsc::UnboundedReceiver<String>>,
    pub ai_loading: bool,

    // AI caches for lazy explanation/diagram generation
    pub explanation_cache: ExplanationCache,
    pub diagram_cache: DiagramCache,
    /// Receiver for async AI explanation results: (concept_name, explanation_text)
    pub ai_explain_rx: Option<mpsc::UnboundedReceiver<(String, String)>>,

    /// Pending dynamic node offer: (suggested_name, description)
    /// Set when AI suggests a new topic. User types 'y' to accept, 'n' to dismiss.
    pub pending_dynamic_node: Option<(String, String)>,

    // Settings overlay
    pub settings_state: Option<SettingsState>,

    // Progress
    pub progress: Progress,
    pub visited_entities: HashSet<EntityId>,
    pub should_quit: bool,
}

impl AppState {
    pub fn new(
        project_path: PathBuf,
        knowledge_graph: KnowledgeGraph,
        concepts: Vec<Concept>,
        flow_analysis: Option<FlowAnalysis>,
        config: Config,
        visited_entities: HashSet<EntityId>,
    ) -> Self {
        let entity_count = knowledge_graph.node_count();
        let concept_count = concepts.len();
        let mut progress = Progress::new(concept_count, entity_count);
        if let Some(ref fa) = flow_analysis {
            progress.sync_flows_total = fa.sync_flows.len();
            progress.async_flows_total = fa.async_flows.len();
        }

        // Recompute progress from persisted visited entities
        let (concepts_completed, entities_visited) =
            storage::recompute_progress(&visited_entities, &concepts, entity_count);
        progress.concepts_completed = concepts_completed;
        progress.entities_visited = entities_visited;

        // Build concept tree (heuristic, no AI)
        let concept_tree = ConceptTree::from_flat_concepts(&concepts, &knowledge_graph);
        let concept_tree_state = ConceptTreeState::new(concept_tree);

        let project_name = project_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "project".to_string());

        Self {
            mode: AppMode::FreeBrowse,
            project_path: project_path.clone(),
            knowledge_graph,
            concepts,
            flow_analysis,
            config,
            theme: Theme::default(),

            file_tree_state: FileTreeState::new(&project_path),
            code_view_state: CodeViewState::new(),
            concept_map_state: ConceptMapState::new(),
            spotlight_state: SpotlightState::new(),
            concept_tree_state: Some(concept_tree_state),
            focus: FocusPane::FileTree,

            current_file: None,
            current_file_content: None,
            highlighted_lines: None,
            breadcrumb: vec![project_name],

            current_callers: Vec::new(),
            current_callees: Vec::new(),
            current_entity_idx: None,

            tutor_concept_name: None,
            tutor_description: None,
            tutor_flow_lines: Vec::new(),
            tutor_scroll_offset: 0,
            tutor_scroll_to_bottom: false,
            tutor_fullscreen: false,

            conversation: Vec::new(),
            input_mode: InputMode::Normal,
            input_buffer: String::new(),
            input_cursor: 0,
            ai_response_rx: None,
            ai_loading: false,

            explanation_cache: ExplanationCache::load(&project_path),
            diagram_cache: DiagramCache::load(&project_path),
            ai_explain_rx: None,
            pending_dynamic_node: None,

            settings_state: None,

            progress,
            visited_entities,
            should_quit: false,
        }
    }

    /// Map a crossterm event to an action and execute it.
    pub fn handle_event(&mut self, event: AppEvent) {
        match event {
            AppEvent::Key(key) => self.handle_key(key),
            AppEvent::Resize(_, _) => {} // ratatui handles resize automatically
            AppEvent::Tick => {}
            AppEvent::Mouse(_) => {} // no mouse handling
        }
    }

    fn handle_key(&mut self, key: KeyEvent) {
        // When settings overlay is open, route all keys to settings handler
        if self.settings_state.is_some() {
            self.handle_settings_key(key);
            return;
        }

        // When in input editing mode, route all keys to input handler
        if self.input_mode == InputMode::Editing {
            self.handle_input_key(key);
            return;
        }

        // When fullscreen overlay is active, block all keys except
        // those relevant to the tutor panel itself (scroll, toggle, input).
        // This prevents Tab/q/L/S from leaking to other panes behind it.
        if self.tutor_fullscreen {
            self.handle_tutor_panel_key(key);
            return;
        }

        // Global keybindings
        match key.code {
            KeyCode::Char('q') => {
                self.should_quit = true;
                return;
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.should_quit = true;
                return;
            }
            KeyCode::Tab => {
                self.cycle_focus();
                return;
            }
            KeyCode::BackTab => {
                self.cycle_focus_reverse();
                return;
            }
            KeyCode::Char('L') => {
                self.toggle_learning_mode();
                return;
            }
            KeyCode::Char('S') => {
                self.settings_state = Some(SettingsState::from_config(&self.config));
                return;
            }
            _ => {}
        }

        // Pane-specific keybindings
        match self.focus {
            FocusPane::FileTree => self.handle_file_tree_key(key),
            FocusPane::ConceptTree => self.handle_concept_tree_key(key),
            FocusPane::CodeView => self.handle_code_view_key(key),
            FocusPane::TutorPanel => self.handle_tutor_panel_key(key),
        }
    }

    fn toggle_learning_mode(&mut self) {
        match self.mode {
            AppMode::FreeBrowse => {
                self.mode = AppMode::Learning;
                // Switch focus to concept tree
                self.focus = FocusPane::ConceptTree;
            }
            AppMode::Learning => {
                self.mode = AppMode::FreeBrowse;
                // Switch focus back to file tree
                if self.focus == FocusPane::ConceptTree {
                    self.focus = FocusPane::FileTree;
                }
            }
        }
    }

    fn handle_file_tree_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.file_tree_state.move_down();
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.file_tree_state.move_up();
            }
            KeyCode::Char('l') | KeyCode::Right => {
                self.file_tree_state.expand(&self.project_path);
            }
            KeyCode::Char('h') | KeyCode::Left => {
                self.file_tree_state.collapse(&self.project_path);
            }
            KeyCode::Enter => {
                self.select_file_tree_entry();
            }
            _ => {}
        }
    }

    fn handle_concept_tree_key(&mut self, key: KeyEvent) {
        if let Some(ref mut ct_state) = self.concept_tree_state {
            match key.code {
                KeyCode::Char('j') | KeyCode::Down => {
                    ct_state.move_down();
                }
                KeyCode::Char('k') | KeyCode::Up => {
                    ct_state.move_up();
                }
                KeyCode::Char('l') | KeyCode::Right => {
                    ct_state.expand_selected();
                }
                KeyCode::Char('h') | KeyCode::Left => {
                    ct_state.collapse_selected();
                }
                KeyCode::Enter => {
                    self.navigate_to_concept();
                }
                KeyCode::Char('n') => {
                    ct_state.next_leaf();
                    self.navigate_to_concept();
                }
                KeyCode::Char('p') => {
                    ct_state.prev_leaf();
                    self.navigate_to_concept();
                }
                KeyCode::Char('m') => {
                    // Drop the mutable borrow before calling open_mermaid_external
                    // which takes &self
                }
                KeyCode::Backspace => {
                    // Go to parent
                    ct_state.collapse_selected();
                }
                _ => {}
            }
        }

        // Handle keys that need &self (not &mut on ct_state)
        if let KeyCode::Char('m') = key.code {
            self.open_mermaid_external();
        }
    }

    fn handle_code_view_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.code_view_state.scroll_down(1);
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.code_view_state.scroll_up(1);
            }
            KeyCode::Char('d') => {
                // Half-page down
                self.code_view_state.scroll_down(15);
            }
            KeyCode::Char('u') => {
                // Half-page up
                self.code_view_state.scroll_up(15);
            }
            KeyCode::Char('g') => {
                self.code_view_state.scroll_offset = 0;
            }
            KeyCode::Char('G') => {
                self.code_view_state.scroll_offset =
                    self.code_view_state.total_lines.saturating_sub(1);
            }
            KeyCode::Char('m') if self.mode == AppMode::Learning => {
                self.open_mermaid_external();
            }
            _ => {}
        }
    }

    fn handle_tutor_panel_key(&mut self, key: KeyEvent) {
        // Ctrl+d / Ctrl+u for half-page scroll
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            match key.code {
                KeyCode::Char('d') => {
                    self.tutor_scroll_to_bottom = false;
                    self.tutor_scroll_offset += 15;
                    return;
                }
                KeyCode::Char('u') => {
                    self.tutor_scroll_to_bottom = false;
                    self.tutor_scroll_offset = self.tutor_scroll_offset.saturating_sub(15);
                    return;
                }
                _ => {}
            }
        }

        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset += 1;
            }
            KeyCode::Char('k') | KeyCode::Up => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset = self.tutor_scroll_offset.saturating_sub(1);
            }
            KeyCode::PageDown => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset += 15;
            }
            KeyCode::PageUp => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset = self.tutor_scroll_offset.saturating_sub(15);
            }
            KeyCode::Char('G') => {
                // Jump to bottom (vim-style)
                self.tutor_scroll_to_bottom = true;
            }
            KeyCode::Char('g') => {
                // Jump to top (vim-style gg — single g for simplicity)
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset = 0;
            }
            KeyCode::Char('f') => {
                self.tutor_fullscreen = !self.tutor_fullscreen;
            }
            KeyCode::Char('m') if self.mode == AppMode::Learning => {
                self.open_mermaid_external();
            }
            KeyCode::Char('i') if self.mode == AppMode::Learning => {
                self.input_mode = InputMode::Editing;
                self.input_buffer.clear();
                self.input_cursor = 0;
            }
            KeyCode::Esc if self.tutor_fullscreen => {
                self.tutor_fullscreen = false;
            }
            _ => {}
        }
    }

    fn handle_settings_key(&mut self, key: KeyEvent) {
        let editing = self.settings_state.as_ref().map_or(false, |s| s.editing);

        if editing {
            // Text editing mode for Model or BaseUrl fields
            match key.code {
                KeyCode::Esc => {
                    // Discard edit, exit editing
                    if let Some(ref mut ss) = self.settings_state {
                        ss.editing = false;
                        ss.edit_buffer.clear();
                        ss.edit_cursor = 0;
                    }
                }
                KeyCode::Enter => {
                    // Commit edit buffer to the appropriate field
                    if let Some(ref mut ss) = self.settings_state {
                        let value = ss.edit_buffer.clone();
                        match ss.selected_field {
                            SettingsField::Model => ss.model = value,
                            SettingsField::BaseUrl => ss.base_url = value,
                            SettingsField::Provider => {} // shouldn't happen
                        }
                        ss.editing = false;
                        ss.edit_buffer.clear();
                        ss.edit_cursor = 0;
                    }
                }
                KeyCode::Char(c) => {
                    if let Some(ref mut ss) = self.settings_state {
                        ss.edit_buffer.insert(ss.edit_cursor, c);
                        ss.edit_cursor += 1;
                    }
                }
                KeyCode::Backspace => {
                    if let Some(ref mut ss) = self.settings_state {
                        if ss.edit_cursor > 0 {
                            ss.edit_cursor -= 1;
                            ss.edit_buffer.remove(ss.edit_cursor);
                        }
                    }
                }
                KeyCode::Left => {
                    if let Some(ref mut ss) = self.settings_state {
                        ss.edit_cursor = ss.edit_cursor.saturating_sub(1);
                    }
                }
                KeyCode::Right => {
                    if let Some(ref mut ss) = self.settings_state {
                        if ss.edit_cursor < ss.edit_buffer.len() {
                            ss.edit_cursor += 1;
                        }
                    }
                }
                KeyCode::Home => {
                    if let Some(ref mut ss) = self.settings_state {
                        ss.edit_cursor = 0;
                    }
                }
                KeyCode::End => {
                    if let Some(ref mut ss) = self.settings_state {
                        ss.edit_cursor = ss.edit_buffer.len();
                    }
                }
                _ => {}
            }
            return;
        }

        // Normal settings navigation
        match key.code {
            KeyCode::Char('j') | KeyCode::Down => {
                if let Some(ref mut ss) = self.settings_state {
                    ss.selected_field = ss.selected_field.next();
                }
            }
            KeyCode::Char('k') | KeyCode::Up => {
                if let Some(ref mut ss) = self.settings_state {
                    ss.selected_field = ss.selected_field.prev();
                }
            }
            KeyCode::Char('h') | KeyCode::Left => {
                // Cycle provider backward (only on Provider field)
                if let Some(ref mut ss) = self.settings_state {
                    if ss.selected_field == SettingsField::Provider {
                        let new_provider = ss.provider.prev();
                        ss.provider = new_provider;
                        ss.model = new_provider.default_model().to_string();
                        ss.base_url = new_provider.default_base_url().to_string();
                    }
                }
            }
            KeyCode::Char('l') | KeyCode::Right => {
                // Cycle provider forward (only on Provider field)
                if let Some(ref mut ss) = self.settings_state {
                    if ss.selected_field == SettingsField::Provider {
                        let new_provider = ss.provider.next();
                        ss.provider = new_provider;
                        ss.model = new_provider.default_model().to_string();
                        ss.base_url = new_provider.default_base_url().to_string();
                    }
                }
            }
            KeyCode::Enter => {
                if let Some(ref mut ss) = self.settings_state {
                    match ss.selected_field {
                        SettingsField::Provider => {
                            // Cycle provider forward on Enter
                            let new_provider = ss.provider.next();
                            ss.provider = new_provider;
                            ss.model = new_provider.default_model().to_string();
                            ss.base_url = new_provider.default_base_url().to_string();
                        }
                        SettingsField::Model => {
                            ss.edit_buffer = ss.model.clone();
                            ss.edit_cursor = ss.edit_buffer.len();
                            ss.editing = true;
                        }
                        SettingsField::BaseUrl => {
                            ss.edit_buffer = ss.base_url.clone();
                            ss.edit_cursor = ss.edit_buffer.len();
                            ss.editing = true;
                        }
                    }
                }
            }
            KeyCode::Char('s') => {
                // Save and close
                self.apply_settings();
            }
            KeyCode::Esc | KeyCode::Char('S') => {
                // Cancel — close without saving
                self.settings_state = None;
            }
            _ => {}
        }
    }

    fn apply_settings(&mut self) {
        if let Some(ss) = self.settings_state.take() {
            self.config.ai.provider = ss.provider;
            self.config.ai.model = ss.model;
            self.config.ai.base_url = ss.base_url;
            if let Err(e) = self.config.save() {
                tracing::warn!("Failed to save config: {}", e);
            }
        }
    }

    fn handle_input_key(&mut self, key: KeyEvent) {
        // Ctrl+H is Backspace on some terminals
        if key.code == KeyCode::Char('h') && key.modifiers.contains(KeyModifiers::CONTROL) {
            self.delete_char_before_cursor();
            return;
        }

        match key.code {
            KeyCode::Esc => {
                // Exit input mode (stays in fullscreen if active)
                self.input_mode = InputMode::Normal;
            }
            KeyCode::Enter => {
                if !self.input_buffer.trim().is_empty() {
                    self.submit_question();
                }
                self.input_mode = InputMode::Normal;
            }
            KeyCode::Char(c) => {
                // Use char-aware insertion
                let byte_pos = self.char_cursor_to_byte_pos();
                self.input_buffer.insert(byte_pos, c);
                self.input_cursor += 1;
            }
            KeyCode::Backspace => {
                self.delete_char_before_cursor();
            }
            KeyCode::Delete => {
                // Delete char after cursor
                let total_chars = self.input_buffer.chars().count();
                if self.input_cursor < total_chars {
                    let byte_pos = self.char_cursor_to_byte_pos();
                    self.input_buffer.remove(byte_pos);
                }
            }
            KeyCode::Left => {
                self.input_cursor = self.input_cursor.saturating_sub(1);
            }
            KeyCode::Right => {
                let total_chars = self.input_buffer.chars().count();
                if self.input_cursor < total_chars {
                    self.input_cursor += 1;
                }
            }
            KeyCode::Home => {
                self.input_cursor = 0;
            }
            KeyCode::End => {
                self.input_cursor = self.input_buffer.chars().count();
            }
            // Allow scrolling the tutor content while typing
            KeyCode::Up => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset = self.tutor_scroll_offset.saturating_sub(3);
            }
            KeyCode::Down => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset += 3;
            }
            KeyCode::PageUp => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset = self.tutor_scroll_offset.saturating_sub(15);
            }
            KeyCode::PageDown => {
                self.tutor_scroll_to_bottom = false;
                self.tutor_scroll_offset += 15;
            }
            _ => {}
        }
    }

    /// Convert char-based cursor position to byte offset in input_buffer.
    fn char_cursor_to_byte_pos(&self) -> usize {
        self.input_buffer
            .char_indices()
            .nth(self.input_cursor)
            .map(|(i, _)| i)
            .unwrap_or(self.input_buffer.len())
    }

    /// Delete the character before the cursor (Backspace).
    fn delete_char_before_cursor(&mut self) {
        if self.input_cursor > 0 {
            self.input_cursor -= 1;
            let byte_pos = self.char_cursor_to_byte_pos();
            self.input_buffer.remove(byte_pos);
        }
    }

    /// Submit the current input buffer as a question to the AI.
    fn submit_question(&mut self) {
        let question = self.input_buffer.trim().to_string();
        if question.is_empty() {
            return;
        }

        // Handle pending dynamic node offer (y/n)
        if let Some((ref name, ref desc)) = self.pending_dynamic_node.clone() {
            let response_lower = question.to_lowercase();
            if response_lower == "y" || response_lower == "yes" {
                // Create the dynamic node under the current concept's parent (or root)
                let parent_id = self.concept_tree_state.as_ref()
                    .and_then(|ct| ct.tree.node(ct.current_node))
                    .and_then(|n| n.parent)
                    .unwrap_or(0);

                if let Some(ref mut ct_state) = self.concept_tree_state {
                    let new_id = ct_state.tree.add_dynamic_node(
                        name.clone(),
                        desc.clone(),
                        Vec::new(),
                        parent_id,
                    );
                    self.conversation.push(ConversationMessage {
                        role: "assistant".to_string(),
                        content: format!("Created concept node \"{}\" in the tree.", name),
                    });
                    tracing::info!("Created dynamic concept node: {} (id={})", name, new_id);
                }
            } else {
                self.conversation.push(ConversationMessage {
                    role: "user".to_string(),
                    content: question.clone(),
                });
                self.conversation.push(ConversationMessage {
                    role: "assistant".to_string(),
                    content: "Dismissed topic suggestion.".to_string(),
                });
            }
            self.pending_dynamic_node = None;
            self.input_buffer.clear();
            self.input_cursor = 0;
            return;
        }

        // Add user message to conversation
        self.conversation.push(ConversationMessage {
            role: "user".to_string(),
            content: question.clone(),
        });
        // Auto-scroll to show the new message
        self.tutor_scroll_to_bottom = true;

        // Check if AI is available
        if !self.config.ai_available() {
            self.conversation.push(ConversationMessage {
                role: "assistant".to_string(),
                content: match self.config.ai.provider.env_var_name() {
                    Some(var) => format!(
                        "AI features require an API key. Set {} environment variable or configure in .codenav/config.toml",
                        var
                    ),
                    None => format!(
                        "AI features not available for {} provider. Check your configuration in .codenav/config.toml",
                        self.config.ai.provider
                    ),
                },
            });
            self.input_buffer.clear();
            self.input_cursor = 0;
            return;
        }

        // Build context for the AI
        let concept_context = self.build_conversation_context();

        // Spawn async AI request
        let provider = self.config.ai.provider;
        let api_key = self.config.effective_api_key().unwrap_or_default();
        let model = self.config.ai.model.clone();
        let base_url = self.config.ai.base_url.clone();

        let (tx, rx) = mpsc::unbounded_channel();
        self.ai_response_rx = Some(rx);
        self.ai_loading = true;

        // Build messages for the API
        let mut messages = Vec::new();
        // Include last few conversation messages for context
        let history_start = self.conversation.len().saturating_sub(6);
        for msg in &self.conversation[history_start..] {
            messages.push(crate::ai::client::Message {
                role: msg.role.clone(),
                content: msg.content.clone(),
            });
        }

        tokio::spawn(async move {
            let client = crate::ai::client::create_client_from_parts(
                provider, api_key, model, base_url,
            );

            let system = format!(
                "You are a code tutor helping a developer understand a codebase. \
                 Current context:\n{}\n\n\
                 Answer questions about this code concept clearly and concisely. \
                 If the user asks about something that relates to a topic NOT covered by the current concept, \
                 include exactly one line at the end of your response in this format:\n\
                 [SUGGEST_TOPIC: TopicName | Brief description of what this topic covers]\n\
                 Only include this marker when the question genuinely involves a different topic. \
                 Do not include it for questions within the current concept's scope.",
                concept_context
            );

            match client.complete(messages, &system, 2048).await {
                Ok(response) => {
                    let _ = tx.send(response);
                }
                Err(e) => {
                    let _ = tx.send(format!("Error: {}", e));
                }
            }
        });

        self.input_buffer.clear();
        self.input_cursor = 0;
    }

    /// Build context string about the current concept for AI conversation.
    fn build_conversation_context(&self) -> String {
        let mut context = String::new();

        if let Some(ref name) = self.tutor_concept_name {
            context.push_str(&format!("Concept: {}\n", name));
        }
        if let Some(ref desc) = self.tutor_description {
            context.push_str(&format!("Description: {}\n", desc));
        }

        // Add entity names
        if let Some(ref ct_state) = self.concept_tree_state {
            if let Some(node) = ct_state.tree.node(ct_state.current_node) {
                let names: Vec<String> = node
                    .entity_ids
                    .iter()
                    .filter_map(|&id| {
                        self.knowledge_graph
                            .entity_by_id(id)
                            .map(|e| format!("{} ({})", e.symbol.name, e.symbol.kind))
                    })
                    .take(20)
                    .collect();
                if !names.is_empty() {
                    context.push_str(&format!("Symbols: {}\n", names.join(", ")));
                }
            }
        }

        if !self.tutor_flow_lines.is_empty() {
            context.push_str("Flows:\n");
            for line in &self.tutor_flow_lines {
                context.push_str(&format!("  {}\n", line));
            }
        }

        // Include currently viewed file and the visible code region
        if let Some(ref file_path) = self.current_file {
            context.push_str(&format!("\nCurrently viewing file: {}\n", file_path.display()));
        }
        if let Some(ref content) = self.current_file_content {
            let lines: Vec<&str> = content.lines().collect();
            let scroll = self.code_view_state.scroll_offset;
            // Include a window of code around the viewport (roughly 60 lines)
            let start = scroll;
            let end = (scroll + 60).min(lines.len());
            if start < lines.len() {
                context.push_str(&format!(
                    "\nCode visible in editor (lines {}-{}):\n```\n",
                    start + 1,
                    end
                ));
                for (i, line) in lines[start..end].iter().enumerate() {
                    context.push_str(&format!("{:>4} | {}\n", start + i + 1, line));
                }
                context.push_str("```\n");
            }
        }

        context
    }

    /// Check for AI responses (call from event loop).
    pub fn poll_ai_response(&mut self) {
        if let Some(ref mut rx) = self.ai_response_rx {
            match rx.try_recv() {
                Ok(response) => {
                    // Check for [SUGGEST_TOPIC: Name | Description] marker
                    let (clean_response, suggestion) = extract_topic_suggestion(&response);

                    self.conversation.push(ConversationMessage {
                        role: "assistant".to_string(),
                        content: clean_response,
                    });

                    if let Some((name, desc)) = suggestion {
                        self.pending_dynamic_node = Some((name.clone(), desc.clone()));
                        self.conversation.push(ConversationMessage {
                            role: "assistant".to_string(),
                            content: format!(
                                "Create concept node for \"{}\"? Type 'y' to accept or 'n' to dismiss.",
                                name
                            ),
                        });
                    }

                    self.ai_loading = false;
                    self.ai_response_rx = None;
                    // Auto-scroll to show the new response
                    self.tutor_scroll_to_bottom = true;
                }
                Err(mpsc::error::TryRecvError::Empty) => {
                    // Still waiting
                }
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.ai_loading = false;
                    self.ai_response_rx = None;
                }
            }
        }

        // Poll for AI explanation results
        if let Some(ref mut rx) = self.ai_explain_rx {
            match rx.try_recv() {
                Ok((concept_name, explanation)) => {
                    // Cache the explanation
                    self.explanation_cache.insert(concept_name.clone(), explanation.clone());
                    if let Err(e) = self.explanation_cache.save(&self.project_path) {
                        tracing::warn!("Failed to save explanation cache: {}", e);
                    }

                    // Update tutor panel if still viewing this concept
                    if self.tutor_concept_name.as_deref() == Some(&concept_name) {
                        self.tutor_description = Some(explanation);
                    }

                    // Also store in the tree node for persistence
                    if let Some(ref mut ct_state) = self.concept_tree_state {
                        for node in &mut ct_state.tree.nodes {
                            if node.name == concept_name {
                                node.explanation = Some(
                                    self.explanation_cache.get(&concept_name)
                                        .cloned()
                                        .unwrap_or_default()
                                );
                                break;
                            }
                        }
                    }

                    self.ai_explain_rx = None;
                }
                Err(mpsc::error::TryRecvError::Empty) => {}
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    self.ai_explain_rx = None;
                }
            }
        }
    }

    fn cycle_focus(&mut self) {
        self.focus = match self.mode {
            AppMode::FreeBrowse => match self.focus {
                FocusPane::FileTree => FocusPane::CodeView,
                FocusPane::CodeView => FocusPane::TutorPanel,
                FocusPane::TutorPanel => FocusPane::FileTree,
                FocusPane::ConceptTree => FocusPane::CodeView,
            },
            AppMode::Learning => match self.focus {
                FocusPane::ConceptTree => FocusPane::CodeView,
                FocusPane::CodeView => FocusPane::TutorPanel,
                FocusPane::TutorPanel => FocusPane::ConceptTree,
                FocusPane::FileTree => FocusPane::ConceptTree,
            },
        };
    }

    fn cycle_focus_reverse(&mut self) {
        self.focus = match self.mode {
            AppMode::FreeBrowse => match self.focus {
                FocusPane::FileTree => FocusPane::TutorPanel,
                FocusPane::CodeView => FocusPane::FileTree,
                FocusPane::TutorPanel => FocusPane::CodeView,
                FocusPane::ConceptTree => FocusPane::TutorPanel,
            },
            AppMode::Learning => match self.focus {
                FocusPane::ConceptTree => FocusPane::TutorPanel,
                FocusPane::CodeView => FocusPane::ConceptTree,
                FocusPane::TutorPanel => FocusPane::CodeView,
                FocusPane::FileTree => FocusPane::TutorPanel,
            },
        };
    }

    fn select_file_tree_entry(&mut self) {
        let path = match self.file_tree_state.selected_path() {
            Some(p) => p.clone(),
            None => return,
        };

        if path.is_dir() {
            self.file_tree_state.toggle_expand(&self.project_path);
        } else if path.is_file() {
            self.open_file(&path);
        }
    }

    /// Navigate to the currently selected concept node.
    /// Loads the first file containing this concept's entities and highlights them.
    fn navigate_to_concept(&mut self) {
        let (node_entity_ids, node_name, node_desc) = {
            let ct_state = match self.concept_tree_state.as_ref() {
                Some(s) => s,
                None => return,
            };
            let node_id = match ct_state.selected_node_id() {
                Some(id) => id,
                None => return,
            };
            let node = match ct_state.tree.node(node_id) {
                Some(n) => n,
                None => return,
            };
            if node.entity_ids.is_empty() {
                return;
            }
            (
                node.entity_ids.clone(),
                node.name.clone(),
                node.description.clone(),
            )
        };

        // Update current concept node
        if let Some(ref mut ct_state) = self.concept_tree_state {
            if let Some(node_id) = ct_state.selected_node_id() {
                ct_state.current_node = node_id;
            }
        }

        // Find the first entity to determine which file to open
        let first_entity = node_entity_ids
            .iter()
            .find_map(|&id| self.knowledge_graph.entity_by_id(id));

        if let Some(entity) = first_entity {
            let path = entity.symbol.file_path.clone();
            let scroll_to = entity.symbol.line_start;

            // Open the file
            self.open_file(&path);

            // Scroll to the first entity
            self.code_view_state.scroll_offset = scroll_to.saturating_sub(3);

            // Set spotlight lines for all entities in this concept that are in this file
            let mut spotlight_lines = Vec::new();
            for &eid in &node_entity_ids {
                if let Some(e) = self.knowledge_graph.entity_by_id(eid) {
                    if e.symbol.file_path == path {
                        for line in e.symbol.line_start..=e.symbol.line_end {
                            spotlight_lines.push(line);
                        }
                    }
                }
            }
            spotlight_lines.sort();
            spotlight_lines.dedup();
            self.spotlight_state.spotlight_lines = spotlight_lines;
        }

        // Clear conversation and pending offers when navigating to a new concept
        self.conversation.clear();
        self.pending_dynamic_node = None;

        // Build tutor panel content for this concept
        self.tutor_concept_name = Some(node_name.clone());
        self.tutor_scroll_offset = 0;

        // Check for cached AI explanation, otherwise use heuristic description
        if let Some(cached) = self.explanation_cache.get(&node_name) {
            self.tutor_description = Some(cached.clone());
        } else {
            self.tutor_description = Some(node_desc.clone());
            // Trigger lazy AI explanation if available
            self.request_ai_explanation(&node_name, &node_entity_ids);
        }

        // Build flow lines from the concept's entities
        self.tutor_flow_lines = self.build_concept_flow_lines(&node_entity_ids);
    }

    /// Request an AI explanation for a concept asynchronously.
    fn request_ai_explanation(&mut self, concept_name: &str, entity_ids: &[EntityId]) {
        if !self.config.ai_available() {
            return;
        }

        let api_key = match self.config.effective_api_key() {
            Some(k) => k,
            None => return,
        };
        let provider = self.config.ai.provider;
        let model = self.config.ai.model.clone();
        let base_url = self.config.ai.base_url.clone();
        let name = concept_name.to_string();

        // Build symbol info for the prompt
        let symbol_info: Vec<String> = entity_ids
            .iter()
            .filter_map(|&id| self.knowledge_graph.entity_by_id(id))
            .map(|e| {
                let mut info = format!("{} {} ({})", e.symbol.kind, e.symbol.name,
                    e.symbol.file_path.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default());
                if let Some(ref doc) = e.symbol.docstring {
                    let short_doc: String = doc.lines().take(2).collect::<Vec<_>>().join(" ");
                    info.push_str(&format!(" — {}", short_doc));
                }
                info
            })
            .take(30)
            .collect();

        let flow_info = self.build_concept_flow_lines(entity_ids).join("\n");
        let symbol_text = symbol_info.join("\n");

        let (tx, rx) = mpsc::unbounded_channel();
        self.ai_explain_rx = Some(rx);

        tokio::spawn(async move {
            let client = crate::ai::client::create_client_from_parts(provider, api_key, model, base_url);
            let user_msg = crate::ai::prompts::build_explain_prompt(&name, &symbol_text, &flow_info);
            let messages = vec![crate::ai::client::Message {
                role: "user".to_string(),
                content: user_msg,
            }];

            match client.complete(messages, crate::ai::prompts::CONCEPT_EXPLANATION_SYSTEM, 1024).await {
                Ok(explanation) => {
                    let _ = tx.send((name, explanation));
                }
                Err(e) => {
                    tracing::warn!("AI explanation failed: {}", e);
                }
            }
        });
    }

    /// Build ASCII flow description lines for a concept's entities.
    fn build_concept_flow_lines(&self, entity_ids: &[EntityId]) -> Vec<String> {
        let mut lines = Vec::new();

        // Find sync flows that involve these entities
        if let Some(ref fa) = self.flow_analysis {
            let entity_set: HashSet<EntityId> = entity_ids.iter().copied().collect();

            for flow in &fa.sync_flows {
                // Check if this flow's entry point is in our entity set
                if !entity_set.contains(&flow.entry_point) {
                    continue;
                }

                let entry_name = self
                    .knowledge_graph
                    .entity_by_id(flow.entry_point)
                    .map(|e| e.symbol.name.as_str())
                    .unwrap_or("?");

                let callees: Vec<String> = flow
                    .nodes
                    .iter()
                    .skip(1) // Skip entry point
                    .filter(|id| entity_set.contains(id))
                    .filter_map(|&id| {
                        self.knowledge_graph
                            .entity_by_id(id)
                            .map(|e| e.symbol.name.clone())
                    })
                    .collect();

                if callees.is_empty() {
                    lines.push(format!("  {}()", entry_name));
                } else {
                    let chain = callees.join(" -> ");
                    lines.push(format!("  {} -> {}", entry_name, chain));
                }
            }

            // Find async connections involving these entities
            for conn in &fa.async_connections {
                if entity_set.contains(&conn.write_symbol)
                    || entity_set.contains(&conn.read_symbol)
                {
                    let writer = self
                        .knowledge_graph
                        .entity_by_id(conn.write_symbol)
                        .map(|e| e.symbol.name.as_str())
                        .unwrap_or("?");
                    let reader = self
                        .knowledge_graph
                        .entity_by_id(conn.read_symbol)
                        .map(|e| e.symbol.name.as_str())
                        .unwrap_or("?");
                    lines.push(format!(
                        "  [async] {} writes {} (read by {})",
                        writer, conn.field, reader
                    ));
                }
            }
        }

        lines
    }

    /// Open the current concept's mermaid diagram externally.
    fn open_mermaid_external(&mut self) {
        let ct_state = match self.concept_tree_state.as_ref() {
            Some(s) => s,
            None => return,
        };
        let node = match ct_state.tree.node(ct_state.current_node) {
            Some(n) if !n.entity_ids.is_empty() => n,
            _ => return,
        };

        let node_name = node.name.clone();

        // Check: node's cached AI mermaid → diagram cache → deterministic fallback
        let mermaid = if let Some(ref src) = node.mermaid_source {
            src.clone()
        } else if let Some(cached) = self.diagram_cache.get(&node_name) {
            cached.clone()
        } else {
            let generated = diagrams::generate_mermaid_deterministic(
                node,
                &self.knowledge_graph,
                self.flow_analysis.as_ref(),
            );
            // Cache the deterministic diagram
            self.diagram_cache.insert(node_name.clone(), generated.clone());
            if let Err(e) = self.diagram_cache.save(&self.project_path) {
                tracing::warn!("Failed to save diagram cache: {}", e);
            }
            generated
        };

        if let Err(e) = diagrams::open_mermaid_external(&mermaid, &node_name) {
            tracing::warn!("Failed to open mermaid diagram: {}", e);
        }
    }

    fn open_file(&mut self, path: &Path) {
        let content = match std::fs::read_to_string(path) {
            Ok(c) => c,
            Err(e) => {
                tracing::warn!("Failed to read {}: {}", path.display(), e);
                return;
            }
        };

        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .unwrap_or_default();

        let highlighted = syntax::highlight_code(&content, &ext);

        self.code_view_state.total_lines = highlighted.len();
        self.code_view_state.reset();
        self.highlighted_lines = Some(highlighted);
        self.current_file_content = Some(content);
        self.current_file = Some(path.to_path_buf());
        self.file_tree_state.current_file = Some(path.to_path_buf());

        // Clear spotlight when opening a new file (will be re-set by navigate_to_concept if needed)
        self.spotlight_state.spotlight_lines.clear();

        // Update breadcrumb
        self.update_breadcrumb(path);

        // Update call graph info for the first function in this file
        self.update_call_graph_for_file(path);

        // Mark all entities in this file as visited
        self.mark_file_entities_visited(path);

        // Auto-focus code view (unless we're in concept tree navigation)
        if self.focus != FocusPane::ConceptTree {
            self.focus = FocusPane::CodeView;
        }
    }

    fn mark_file_entities_visited(&mut self, path: &Path) {
        let symbols = self.knowledge_graph.symbols_in_file(path);
        for entity in &symbols {
            self.visited_entities.insert(entity.symbol.id);
        }

        // Recompute progress
        let (concepts_completed, entities_visited) = storage::recompute_progress(
            &self.visited_entities,
            &self.concepts,
            self.progress.entities_total,
        );
        self.progress.concepts_completed = concepts_completed;
        self.progress.entities_visited = entities_visited;
    }

    fn update_breadcrumb(&mut self, path: &Path) {
        let project_name = self
            .project_path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| "project".to_string());

        let mut parts = vec![project_name];

        if let Ok(relative) = path.strip_prefix(&self.project_path) {
            for component in relative.components() {
                parts.push(component.as_os_str().to_string_lossy().to_string());
            }
        }

        // In learning mode, append concept name
        if self.mode == AppMode::Learning {
            if let Some(ref name) = self.tutor_concept_name {
                parts.push(name.clone());
            }
        }

        self.breadcrumb = parts;
    }

    fn update_call_graph_for_file(&mut self, path: &Path) {
        let symbols = self.knowledge_graph.symbols_in_file(path);

        // Find first function in file
        let first_fn = symbols
            .iter()
            .find(|e| e.symbol.kind == SymbolKind::Function);

        match first_fn {
            Some(entity) => {
                let id = entity.symbol.id;
                self.current_entity_idx = Some(id);
                self.current_callers = self
                    .knowledge_graph
                    .callers_of(id)
                    .iter()
                    .map(|e| e.symbol.name.clone())
                    .collect();
                self.current_callees = self
                    .knowledge_graph
                    .callees_of(id)
                    .iter()
                    .map(|e| e.symbol.name.clone())
                    .collect();
            }
            None => {
                self.current_entity_idx = None;
                self.current_callers.clear();
                self.current_callees.clear();
            }
        }
    }

    pub fn current_entity(&self) -> Option<&crate::knowledge::entities::Entity> {
        self.current_entity_idx
            .and_then(|id| self.knowledge_graph.entity_by_id(id))
    }

    pub fn keybindings(&self) -> Vec<(&str, &str)> {
        match self.mode {
            AppMode::FreeBrowse => match self.focus {
                FocusPane::FileTree => vec![
                    ("j/k", "Navigate"),
                    ("h/l", "Collapse/Expand"),
                    ("Enter", "Open"),
                    ("L", "Learn"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
                FocusPane::CodeView => vec![
                    ("j/k", "Scroll"),
                    ("d/u", "Page down/up"),
                    ("g/G", "Top/Bottom"),
                    ("L", "Learn"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
                FocusPane::TutorPanel => vec![
                    ("j/k", "Scroll"),
                    ("f", "Fullscreen"),
                    ("L", "Learn"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
                FocusPane::ConceptTree => vec![
                    ("L", "Learn"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
            },
            AppMode::Learning => match self.focus {
                FocusPane::ConceptTree => vec![
                    ("j/k", "Navigate"),
                    ("h/l", "Collapse/Expand"),
                    ("Enter", "Dive in"),
                    ("n/p", "Next/Prev"),
                    ("m", "Mermaid"),
                    ("L", "Browse"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
                FocusPane::CodeView => vec![
                    ("j/k", "Scroll"),
                    ("d/u", "Page down/up"),
                    ("m", "Mermaid"),
                    ("L", "Browse"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
                FocusPane::TutorPanel => vec![
                    ("j/k", "Scroll"),
                    ("i", "Ask AI"),
                    ("f", "Fullscreen"),
                    ("m", "Mermaid"),
                    ("L", "Browse"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
                FocusPane::FileTree => vec![
                    ("L", "Browse"),
                    ("S", "Settings"),
                    ("Tab", "Switch pane"),
                    ("q", "Quit"),
                ],
            },
        }
    }

    pub fn mode_name(&self) -> &str {
        match self.mode {
            AppMode::FreeBrowse => "Free Browse",
            AppMode::Learning => "Learning Mode",
        }
    }
}

/// Extract a [SUGGEST_TOPIC: Name | Description] marker from an AI response.
/// Returns (cleaned response text, optional (name, description) pair).
fn extract_topic_suggestion(response: &str) -> (String, Option<(String, String)>) {
    let marker_prefix = "[SUGGEST_TOPIC:";
    if let Some(start) = response.find(marker_prefix) {
        let after_marker = &response[start + marker_prefix.len()..];
        if let Some(end) = after_marker.find(']') {
            let inner = after_marker[..end].trim();
            let suggestion = if let Some(pipe_pos) = inner.find('|') {
                let name = inner[..pipe_pos].trim().to_string();
                let desc = inner[pipe_pos + 1..].trim().to_string();
                Some((name, desc))
            } else {
                let name = inner.to_string();
                Some((name.clone(), format!("Topic related to {}", name)))
            };

            // Remove the marker line from the response
            let clean = response[..start].trim_end().to_string();
            return (clean, suggestion);
        }
    }
    (response.to_string(), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_topic_no_marker() {
        let (clean, suggestion) = extract_topic_suggestion("This is a normal response.");
        assert_eq!(clean, "This is a normal response.");
        assert!(suggestion.is_none());
    }

    #[test]
    fn test_extract_topic_with_name_and_desc() {
        let response = "Here is my answer about the code.\n[SUGGEST_TOPIC: Error Handling | Covers error propagation patterns]";
        let (clean, suggestion) = extract_topic_suggestion(response);
        assert_eq!(clean, "Here is my answer about the code.");
        let (name, desc) = suggestion.unwrap();
        assert_eq!(name, "Error Handling");
        assert_eq!(desc, "Covers error propagation patterns");
    }

    #[test]
    fn test_extract_topic_name_only() {
        let response = "Some answer.\n[SUGGEST_TOPIC: Config System]";
        let (clean, suggestion) = extract_topic_suggestion(response);
        assert_eq!(clean, "Some answer.");
        let (name, desc) = suggestion.unwrap();
        assert_eq!(name, "Config System");
        assert!(desc.contains("Config System"));
    }

    #[test]
    fn test_extract_topic_incomplete_marker() {
        // Missing closing bracket
        let response = "Answer\n[SUGGEST_TOPIC: Something";
        let (clean, suggestion) = extract_topic_suggestion(response);
        assert_eq!(clean, "Answer\n[SUGGEST_TOPIC: Something");
        assert!(suggestion.is_none());
    }

    #[test]
    fn test_extract_topic_marker_in_middle() {
        let response = "Start.\n[SUGGEST_TOPIC: Topic | Desc]\nMore text after.";
        let (clean, suggestion) = extract_topic_suggestion(response);
        assert_eq!(clean, "Start.");
        assert!(suggestion.is_some());
    }

    #[test]
    fn test_concept_tree_state_visible_nodes() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                crate::knowledge::concept_tree::ConceptNode {
                    id: 0, name: "Root".into(), description: "".into(),
                    children: vec![1, 2], parent: None,
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                crate::knowledge::concept_tree::ConceptNode {
                    id: 1, name: "A".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![10], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                crate::knowledge::concept_tree::ConceptNode {
                    id: 2, name: "B".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![11], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
            ],
            root_id: 0,
        };

        let state = ConceptTreeState::new(tree);
        // Root is expanded by default
        let visible = state.visible_nodes();
        assert_eq!(visible.len(), 3); // Root, A, B
        assert_eq!(visible[0].0, 0);
        assert_eq!(visible[1].0, 1);
        assert_eq!(visible[2].0, 2);
    }

    #[test]
    fn test_concept_tree_state_collapse_expand() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                crate::knowledge::concept_tree::ConceptNode {
                    id: 0, name: "Root".into(), description: "".into(),
                    children: vec![1], parent: None,
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                crate::knowledge::concept_tree::ConceptNode {
                    id: 1, name: "Child".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![10], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        assert_eq!(state.visible_nodes().len(), 2); // Root + Child

        // Collapse root
        state.collapse_selected(); // selected_idx=0 -> root -> collapse
        assert_eq!(state.visible_nodes().len(), 1); // Just Root

        // Expand root
        state.expand_selected();
        assert_eq!(state.visible_nodes().len(), 2); // Root + Child again
    }

    #[test]
    fn test_concept_tree_state_next_prev_leaf() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                crate::knowledge::concept_tree::ConceptNode {
                    id: 0, name: "Root".into(), description: "".into(),
                    children: vec![1, 2, 3], parent: None,
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                crate::knowledge::concept_tree::ConceptNode {
                    id: 1, name: "A".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![10], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                crate::knowledge::concept_tree::ConceptNode {
                    id: 2, name: "B".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![11], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                crate::knowledge::concept_tree::ConceptNode {
                    id: 3, name: "C".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![12], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        // Start at root (idx 0)
        state.next_leaf(); // Should go to A (idx 1)
        assert_eq!(state.selected_node_id(), Some(1));

        state.next_leaf(); // Should go to B (idx 2)
        assert_eq!(state.selected_node_id(), Some(2));

        state.next_leaf(); // Should go to C (idx 3)
        assert_eq!(state.selected_node_id(), Some(3));

        state.next_leaf(); // No more leaves, should stay
        assert_eq!(state.selected_node_id(), Some(3));

        state.prev_leaf(); // Back to B
        assert_eq!(state.selected_node_id(), Some(2));

        state.prev_leaf(); // Back to A
        assert_eq!(state.selected_node_id(), Some(1));

        state.prev_leaf(); // No more, stay at A
        assert_eq!(state.selected_node_id(), Some(1));
    }

    // Helper to build a tree node concisely
    fn node(id: usize, name: &str, children: Vec<usize>, parent: Option<usize>, entities: Vec<usize>) -> crate::knowledge::concept_tree::ConceptNode {
        crate::knowledge::concept_tree::ConceptNode {
            id, name: name.into(), description: "".into(),
            children, parent,
            entity_ids: entities, sync_flow_ids: vec![],
            explanation: None, mermaid_source: None, is_dynamic: false,
        }
    }

    #[test]
    fn test_next_leaf_auto_expands_collapsed_subtree() {
        // Root(0) -> Group(1) -> Leaf_A(2), Leaf_B(3)
        //         -> Leaf_C(4)
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1, 4], None, vec![]),
                node(1, "Group", vec![2, 3], Some(0), vec![]),
                node(2, "Leaf_A", vec![], Some(1), vec![10]),
                node(3, "Leaf_B", vec![], Some(1), vec![11]),
                node(4, "Leaf_C", vec![], Some(0), vec![12]),
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        // Root is expanded, but Group(1) is NOT expanded by default
        assert!(!state.expanded.contains(&1));

        // Visible: Root, Group, Leaf_C (Group is collapsed so Leaf_A, Leaf_B hidden)
        let visible = state.visible_nodes();
        assert_eq!(visible.len(), 3); // Root, Group, Leaf_C

        // next_leaf should find Leaf_A(2) even though it's in collapsed Group
        state.next_leaf();
        assert_eq!(state.selected_node_id(), Some(2));
        // Group should now be expanded
        assert!(state.expanded.contains(&1));

        // Visible should now include all nodes
        let visible = state.visible_nodes();
        assert_eq!(visible.len(), 5); // Root, Group, Leaf_A, Leaf_B, Leaf_C
    }

    #[test]
    fn test_prev_leaf_auto_expands_collapsed_subtree() {
        // Root(0) -> Leaf_A(1)
        //         -> Group(2) -> Leaf_B(3), Leaf_C(4)
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1, 2], None, vec![]),
                node(1, "Leaf_A", vec![], Some(0), vec![10]),
                node(2, "Group", vec![3, 4], Some(0), vec![]),
                node(3, "Leaf_B", vec![], Some(2), vec![11]),
                node(4, "Leaf_C", vec![], Some(2), vec![12]),
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        // Navigate to Leaf_A first
        state.next_leaf();
        assert_eq!(state.selected_node_id(), Some(1));

        // Navigate forward to find Leaf_B (auto-expands Group)
        state.next_leaf();
        assert_eq!(state.selected_node_id(), Some(3));

        // Navigate to Leaf_C
        state.next_leaf();
        assert_eq!(state.selected_node_id(), Some(4));

        // Now collapse Group and adjust selected_idx to Group (last visible after collapse)
        state.expanded.remove(&2);
        // After collapsing: visible = Root(0), Leaf_A(1), Group(2) — 3 items
        // Set selected to Group (index 2)
        state.selected_idx = 2;
        assert_eq!(state.selected_node_id(), Some(2)); // Group

        state.prev_leaf(); // Should find Leaf_A (id=1), since Group isn't a leaf
        assert_eq!(state.selected_node_id(), Some(1));
    }

    #[test]
    fn test_next_leaf_deeply_nested() {
        // Root(0) -> G1(1) -> G2(2) -> Leaf(3)
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1], None, vec![]),
                node(1, "G1", vec![2], Some(0), vec![]),
                node(2, "G2", vec![3], Some(1), vec![]),
                node(3, "Leaf", vec![], Some(2), vec![10]),
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        // Only root is expanded
        assert!(!state.expanded.contains(&1));
        assert!(!state.expanded.contains(&2));

        state.next_leaf();
        assert_eq!(state.selected_node_id(), Some(3));
        // Both G1 and G2 should be expanded
        assert!(state.expanded.contains(&1));
        assert!(state.expanded.contains(&2));
    }

    #[test]
    fn test_move_up_down_boundaries() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1, 2], None, vec![]),
                node(1, "A", vec![], Some(0), vec![10]),
                node(2, "B", vec![], Some(0), vec![11]),
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        assert_eq!(state.selected_idx, 0);

        // Move up at top — should stay
        state.move_up();
        assert_eq!(state.selected_idx, 0);

        // Move down through all
        state.move_down();
        assert_eq!(state.selected_idx, 1);
        state.move_down();
        assert_eq!(state.selected_idx, 2);

        // Move down at bottom — should stay
        state.move_down();
        assert_eq!(state.selected_idx, 2);
    }

    #[test]
    fn test_collapse_leaf_jumps_to_parent() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1], None, vec![]),
                node(1, "Child", vec![], Some(0), vec![10]),
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        state.selected_idx = 1; // Select Child
        state.collapse_selected(); // Child is a leaf → jump to parent
        assert_eq!(state.selected_idx, 0); // Now at Root
    }

    #[test]
    fn test_expand_leaf_is_noop() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1], None, vec![]),
                node(1, "Leaf", vec![], Some(0), vec![10]),
            ],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        state.selected_idx = 1; // Select Leaf
        state.expand_selected(); // Leaf has no children — noop
        assert!(!state.expanded.contains(&1));
    }

    #[test]
    fn test_selected_node_id_out_of_bounds() {
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![node(0, "Root", vec![], None, vec![])],
            root_id: 0,
        };

        let mut state = ConceptTreeState::new(tree);
        state.selected_idx = 999; // Way out of bounds
        assert!(state.selected_node_id().is_none());
    }

    #[test]
    fn test_extract_topic_whitespace_handling() {
        let response = "Answer.\n  [SUGGEST_TOPIC:   Parsing Pipeline   |   Handles AST parsing   ]  ";
        let (clean, suggestion) = extract_topic_suggestion(response);
        assert_eq!(clean, "Answer.");
        let (name, desc) = suggestion.unwrap();
        assert_eq!(name, "Parsing Pipeline");
        assert_eq!(desc, "Handles AST parsing");
    }

    #[test]
    fn test_extract_topic_empty_name() {
        let response = "Answer.\n[SUGGEST_TOPIC: | some desc]";
        let (_, suggestion) = extract_topic_suggestion(response);
        let (name, desc) = suggestion.unwrap();
        assert_eq!(name, "");
        assert_eq!(desc, "some desc");
    }

    // ── End-to-end AI flow tests ──

    /// Helper: create a minimal AppState for testing AI flows.
    fn make_test_app_state() -> AppState {
        let kg = KnowledgeGraph::empty();
        let config = Config::default_for(std::path::Path::new("/tmp/codenav_test"));
        AppState::new(
            std::path::PathBuf::from("/tmp/codenav_test"),
            kg,
            Vec::new(),
            None,
            config,
            HashSet::new(),
        )
    }

    #[test]
    fn test_submit_question_without_ai_key() {
        let mut state = make_test_app_state();
        // Ensure AI is disabled (don't touch env vars — tests run in parallel)
        state.config.no_ai = true;

        state.mode = AppMode::Learning;
        state.input_mode = InputMode::Editing;
        state.input_buffer = "What does this code do?".to_string();
        state.input_cursor = state.input_buffer.len();

        state.submit_question();

        // Should have 2 messages: user question + "AI features require API key" response
        assert_eq!(state.conversation.len(), 2);
        assert_eq!(state.conversation[0].role, "user");
        assert_eq!(state.conversation[0].content, "What does this code do?");
        assert_eq!(state.conversation[1].role, "assistant");
        assert!(state.conversation[1].content.contains("API key"));
        assert!(!state.ai_loading);
        assert!(state.input_buffer.is_empty());
    }

    #[test]
    fn test_submit_question_empty_input_ignored() {
        let mut state = make_test_app_state();
        state.input_buffer = "   ".to_string(); // whitespace only

        state.submit_question();

        assert!(state.conversation.is_empty());
    }

    #[test]
    fn test_submit_question_dynamic_node_accept() {
        let mut state = make_test_app_state();

        // Set up a pending dynamic node offer
        state.pending_dynamic_node = Some(("Error Handling".to_string(), "Covers error propagation.".to_string()));

        // Build concept tree state for the dynamic node to be added to
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![node(0, "Root", vec![], None, vec![])],
            root_id: 0,
        };
        state.concept_tree_state = Some(ConceptTreeState::new(tree));

        // User types "y"
        state.input_buffer = "y".to_string();
        state.input_cursor = 1;

        state.submit_question();

        // Pending should be cleared
        assert!(state.pending_dynamic_node.is_none());
        assert!(state.input_buffer.is_empty());

        // Dynamic node should have been created
        let ct = state.concept_tree_state.as_ref().unwrap();
        assert_eq!(ct.tree.nodes.len(), 2); // Root + new dynamic node
        assert_eq!(ct.tree.nodes[1].name, "Error Handling");
        assert!(ct.tree.nodes[1].is_dynamic);

        // Confirmation message in conversation
        assert!(state.conversation.iter().any(|m| m.content.contains("Created concept node")));
    }

    #[test]
    fn test_submit_question_dynamic_node_reject() {
        let mut state = make_test_app_state();
        state.pending_dynamic_node = Some(("Topic".to_string(), "Desc".to_string()));

        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![node(0, "Root", vec![], None, vec![])],
            root_id: 0,
        };
        state.concept_tree_state = Some(ConceptTreeState::new(tree));

        state.input_buffer = "n".to_string();
        state.input_cursor = 1;

        state.submit_question();

        assert!(state.pending_dynamic_node.is_none());
        // No dynamic node added
        assert_eq!(state.concept_tree_state.as_ref().unwrap().tree.nodes.len(), 1);
        // Dismissal message
        assert!(state.conversation.iter().any(|m| m.content.contains("Dismissed")));
    }

    #[test]
    fn test_submit_question_dynamic_node_accept_yes_full() {
        let mut state = make_test_app_state();
        state.pending_dynamic_node = Some(("Topic".to_string(), "Desc".to_string()));

        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![node(0, "Root", vec![], None, vec![])],
            root_id: 0,
        };
        state.concept_tree_state = Some(ConceptTreeState::new(tree));

        state.input_buffer = "yes".to_string();
        state.input_cursor = 3;

        state.submit_question();

        // "yes" should also be accepted
        assert!(state.pending_dynamic_node.is_none());
        assert_eq!(state.concept_tree_state.as_ref().unwrap().tree.nodes.len(), 2);
    }

    #[test]
    fn test_poll_ai_response_conversation() {
        let mut state = make_test_app_state();

        // Simulate an AI response arriving via channel
        let (tx, rx) = mpsc::unbounded_channel();
        state.ai_response_rx = Some(rx);
        state.ai_loading = true;

        // Send a response
        tx.send("This function handles parsing of Rust AST nodes.".to_string()).unwrap();

        state.poll_ai_response();

        assert!(!state.ai_loading);
        assert!(state.ai_response_rx.is_none());
        assert_eq!(state.conversation.len(), 1);
        assert_eq!(state.conversation[0].role, "assistant");
        assert_eq!(state.conversation[0].content, "This function handles parsing of Rust AST nodes.");
        assert!(state.pending_dynamic_node.is_none());
    }

    #[test]
    fn test_poll_ai_response_with_topic_suggestion() {
        let mut state = make_test_app_state();

        let (tx, rx) = mpsc::unbounded_channel();
        state.ai_response_rx = Some(rx);
        state.ai_loading = true;

        // Send response with SUGGEST_TOPIC marker
        tx.send("This is about error handling.\n[SUGGEST_TOPIC: Error Patterns | Common error propagation patterns in the codebase]".to_string()).unwrap();

        state.poll_ai_response();

        assert!(!state.ai_loading);
        // Should have 2 messages: cleaned response + offer prompt
        assert_eq!(state.conversation.len(), 2);
        assert_eq!(state.conversation[0].content, "This is about error handling.");
        assert!(state.conversation[1].content.contains("Create concept node"));
        assert!(state.conversation[1].content.contains("Error Patterns"));

        // Pending dynamic node should be set
        let (name, desc) = state.pending_dynamic_node.as_ref().unwrap();
        assert_eq!(name, "Error Patterns");
        assert_eq!(desc, "Common error propagation patterns in the codebase");
    }

    #[test]
    fn test_poll_ai_response_no_pending() {
        let mut state = make_test_app_state();

        // No channel set up
        state.poll_ai_response();

        // Should be a no-op
        assert!(state.conversation.is_empty());
        assert!(!state.ai_loading);
    }

    #[test]
    fn test_poll_ai_response_disconnected() {
        let mut state = make_test_app_state();

        let (tx, rx) = mpsc::unbounded_channel();
        state.ai_response_rx = Some(rx);
        state.ai_loading = true;

        // Drop sender without sending — simulates disconnection
        drop(tx);

        state.poll_ai_response();

        assert!(!state.ai_loading);
        assert!(state.ai_response_rx.is_none());
        assert!(state.conversation.is_empty()); // No message added
    }

    #[test]
    fn test_poll_ai_explanation_result() {
        let mut state = make_test_app_state();

        // Set up explanation channel
        let (tx, rx) = mpsc::unbounded_channel();
        state.ai_explain_rx = Some(rx);

        // Set up the tutor panel to show a concept
        state.tutor_concept_name = Some("Parsing".to_string());
        state.tutor_description = Some("Placeholder description".to_string());

        // Send explanation result
        tx.send(("Parsing".to_string(), "AI-generated explanation of the parsing module.".to_string())).unwrap();

        state.poll_ai_response();

        // Tutor description should be updated
        assert_eq!(
            state.tutor_description,
            Some("AI-generated explanation of the parsing module.".to_string())
        );

        // Explanation should be cached
        assert_eq!(
            state.explanation_cache.get("Parsing"),
            Some(&"AI-generated explanation of the parsing module.".to_string())
        );

        assert!(state.ai_explain_rx.is_none());
    }

    #[test]
    fn test_poll_ai_explanation_different_concept() {
        let mut state = make_test_app_state();

        let (tx, rx) = mpsc::unbounded_channel();
        state.ai_explain_rx = Some(rx);

        // User navigated to a different concept while waiting
        state.tutor_concept_name = Some("Rendering".to_string());
        state.tutor_description = Some("Rendering description".to_string());

        // Explanation arrives for old concept
        tx.send(("Parsing".to_string(), "Parsing explanation".to_string())).unwrap();

        state.poll_ai_response();

        // Tutor description should NOT be updated (different concept shown)
        assert_eq!(state.tutor_description, Some("Rendering description".to_string()));

        // But explanation should still be cached for later
        assert_eq!(
            state.explanation_cache.get("Parsing"),
            Some(&"Parsing explanation".to_string())
        );
    }

    #[test]
    fn test_build_conversation_context_empty() {
        let state = make_test_app_state();
        let context = state.build_conversation_context();
        // Should be empty with no concept loaded
        assert!(context.is_empty() || context.trim().is_empty());
    }

    #[test]
    fn test_build_conversation_context_with_concept() {
        let mut state = make_test_app_state();
        state.tutor_concept_name = Some("Graph Building".to_string());
        state.tutor_description = Some("Builds the knowledge graph.".to_string());
        state.tutor_flow_lines = vec![
            "  build_graph -> add_node".to_string(),
            "  build_graph -> add_edge".to_string(),
        ];

        let context = state.build_conversation_context();
        assert!(context.contains("Graph Building"));
        assert!(context.contains("Builds the knowledge graph"));
        assert!(context.contains("build_graph -> add_node"));
    }

    #[test]
    fn test_navigate_to_concept_clears_conversation() {
        let mut state = make_test_app_state();

        // Add some conversation history
        state.conversation.push(ConversationMessage {
            role: "user".to_string(),
            content: "Old question".to_string(),
        });
        state.pending_dynamic_node = Some(("OldTopic".to_string(), "desc".to_string()));

        // Create a tree with entity IDs. KG is empty so entity lookup fails,
        // but conversation.clear() still runs.
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1], None, vec![]),
                node(1, "Leaf", vec![], Some(0), vec![42]),
            ],
            root_id: 0,
        };
        let mut ct_state = ConceptTreeState::new(tree);
        ct_state.selected_idx = 1;
        state.concept_tree_state = Some(ct_state);

        // Pre-populate explanation cache so request_ai_explanation won't be called
        // (it would need a tokio runtime)
        state.explanation_cache.insert("Leaf".to_string(), "cached".to_string());

        state.navigate_to_concept();

        assert!(state.conversation.is_empty());
        assert!(state.pending_dynamic_node.is_none());
    }

    #[test]
    fn test_request_ai_explanation_no_key() {
        let mut state = make_test_app_state();
        state.config.no_ai = true;

        state.request_ai_explanation("Test", &[1, 2, 3]);

        // Should be a no-op (no channel created)
        assert!(state.ai_explain_rx.is_none());
    }

    #[test]
    fn test_mode_toggle() {
        let mut state = make_test_app_state();
        assert_eq!(state.mode, AppMode::FreeBrowse);

        state.toggle_learning_mode();
        assert_eq!(state.mode, AppMode::Learning);
        assert_eq!(state.focus, FocusPane::ConceptTree);

        state.toggle_learning_mode();
        assert_eq!(state.mode, AppMode::FreeBrowse);
        assert_eq!(state.focus, FocusPane::FileTree);
    }

    #[test]
    fn test_focus_cycling_learning_mode() {
        let mut state = make_test_app_state();
        state.mode = AppMode::Learning;
        state.focus = FocusPane::ConceptTree;

        state.cycle_focus();
        assert_eq!(state.focus, FocusPane::CodeView);

        state.cycle_focus();
        assert_eq!(state.focus, FocusPane::TutorPanel);

        state.cycle_focus();
        assert_eq!(state.focus, FocusPane::ConceptTree);
    }

    #[test]
    fn test_focus_cycling_freebrowse_mode() {
        let mut state = make_test_app_state();
        state.mode = AppMode::FreeBrowse;
        state.focus = FocusPane::FileTree;

        state.cycle_focus();
        assert_eq!(state.focus, FocusPane::CodeView);

        state.cycle_focus();
        assert_eq!(state.focus, FocusPane::TutorPanel);

        state.cycle_focus();
        assert_eq!(state.focus, FocusPane::FileTree);
    }

    #[test]
    fn test_input_mode_transitions() {
        let mut state = make_test_app_state();
        state.mode = AppMode::Learning;
        state.focus = FocusPane::TutorPanel;

        // 'i' should enter editing mode
        assert_eq!(state.input_mode, InputMode::Normal);
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)));
        assert_eq!(state.input_mode, InputMode::Editing);

        // Escape should return to normal
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert_eq!(state.input_mode, InputMode::Normal);
    }

    #[test]
    fn test_input_buffer_editing() {
        let mut state = make_test_app_state();
        state.input_mode = InputMode::Editing;

        // Type characters
        state.handle_input_key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
        state.handle_input_key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE));
        assert_eq!(state.input_buffer, "hi");
        assert_eq!(state.input_cursor, 2);

        // Backspace
        state.handle_input_key(KeyEvent::new(KeyCode::Backspace, KeyModifiers::NONE));
        assert_eq!(state.input_buffer, "h");
        assert_eq!(state.input_cursor, 1);

        // Home/End
        state.handle_input_key(KeyEvent::new(KeyCode::Char('e'), KeyModifiers::NONE));
        state.handle_input_key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE));
        state.handle_input_key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE));
        assert_eq!(state.input_cursor, 0);
        state.handle_input_key(KeyEvent::new(KeyCode::End, KeyModifiers::NONE));
        assert_eq!(state.input_cursor, 3); // "hel"

        // Left/Right
        state.handle_input_key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
        assert_eq!(state.input_cursor, 2);
        state.handle_input_key(KeyEvent::new(KeyCode::Right, KeyModifiers::NONE));
        assert_eq!(state.input_cursor, 3);
    }

    #[test]
    fn test_ai_loading_state() {
        let mut state = make_test_app_state();

        // Initially not loading
        assert!(!state.ai_loading);

        // Simulate setting up a response channel (as submit_question would)
        let (_tx, rx) = mpsc::unbounded_channel::<String>();
        state.ai_response_rx = Some(rx);
        state.ai_loading = true;

        assert!(state.ai_loading);
    }

    #[test]
    fn test_explanation_cache_used_on_navigate() {
        let mut state = make_test_app_state();

        // Pre-populate explanation cache
        state.explanation_cache.insert(
            "Leaf".to_string(),
            "Cached explanation for leaf concept.".to_string(),
        );

        // Set up tree with a navigable leaf
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1], None, vec![]),
                node(1, "Leaf", vec![], Some(0), vec![42]),
            ],
            root_id: 0,
        };
        let mut ct_state = ConceptTreeState::new(tree);
        ct_state.selected_idx = 1;
        state.concept_tree_state = Some(ct_state);

        state.navigate_to_concept();

        // Should use cached explanation
        assert_eq!(
            state.tutor_description,
            Some("Cached explanation for leaf concept.".to_string())
        );
    }

    #[test]
    fn test_full_conversation_flow_without_api() {
        let mut state = make_test_app_state();
        state.config.no_ai = true;

        state.mode = AppMode::Learning;
        state.focus = FocusPane::TutorPanel;

        // Enter input mode
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('i'), KeyModifiers::NONE)));
        assert_eq!(state.input_mode, InputMode::Editing);

        // Type a question
        for c in "What is this?".chars() {
            state.handle_input_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE));
        }
        assert_eq!(state.input_buffer, "What is this?");

        // Submit with Enter
        state.handle_input_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        // Should have user question + API key error response
        assert_eq!(state.conversation.len(), 2);
        assert!(state.conversation[1].content.contains("API key"));
        assert!(state.input_buffer.is_empty());
        assert_eq!(state.input_mode, InputMode::Normal);
    }

    #[test]
    fn test_poll_ai_response_error_message() {
        let mut state = make_test_app_state();

        let (tx, rx) = mpsc::unbounded_channel();
        state.ai_response_rx = Some(rx);
        state.ai_loading = true;

        // Simulate an error response from the AI
        tx.send("Error: Claude API returned status 429: rate limited".to_string()).unwrap();

        state.poll_ai_response();

        assert!(!state.ai_loading);
        assert_eq!(state.conversation.len(), 1);
        assert!(state.conversation[0].content.contains("Error:"));
        assert!(state.conversation[0].content.contains("429"));
    }

    #[test]
    fn test_dynamic_node_created_under_correct_parent() {
        let mut state = make_test_app_state();

        // Build a tree: Root -> Group -> Leaf
        let tree = crate::knowledge::concept_tree::ConceptTree {
            nodes: vec![
                node(0, "Root", vec![1], None, vec![]),
                node(1, "Group", vec![2], Some(0), vec![]),
                node(2, "Leaf", vec![], Some(1), vec![42]),
            ],
            root_id: 0,
        };
        let mut ct_state = ConceptTreeState::new(tree);
        ct_state.expanded.insert(1); // expand Group
        ct_state.selected_idx = 2; // select Leaf
        ct_state.current_node = 2; // current = Leaf
        state.concept_tree_state = Some(ct_state);

        // Set up pending dynamic node
        state.pending_dynamic_node = Some(("New Topic".to_string(), "About something new".to_string()));
        state.input_buffer = "y".to_string();
        state.input_cursor = 1;

        state.submit_question();

        // Dynamic node should be created under Leaf's parent (Group, id=1)
        let ct = state.concept_tree_state.as_ref().unwrap();
        let new_node = &ct.tree.nodes[3]; // 4th node (0-indexed)
        assert_eq!(new_node.name, "New Topic");
        assert_eq!(new_node.parent, Some(1)); // Under Group
        assert!(new_node.is_dynamic);
        assert!(ct.tree.nodes[1].children.contains(&3)); // Group's children includes new node
    }

    // ── Settings tests ──

    #[test]
    fn test_settings_open_close() {
        let mut state = make_test_app_state();
        assert!(state.settings_state.is_none());

        // Open settings with Shift+S
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('S'), KeyModifiers::SHIFT)));
        assert!(state.settings_state.is_some());
        let ss = state.settings_state.as_ref().unwrap();
        assert_eq!(ss.provider, state.config.ai.provider);
        assert_eq!(ss.model, state.config.ai.model);
        assert!(!ss.editing);

        // Close with Esc
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(state.settings_state.is_none());
    }

    #[test]
    fn test_settings_cycle_provider() {
        let mut state = make_test_app_state();
        state.settings_state = Some(SettingsState::from_config(&state.config));

        // Default is Openrouter. Cycle forward with 'l' -> Ollama
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)));
        let ss = state.settings_state.as_ref().unwrap();
        assert_eq!(ss.provider, crate::config::Provider::Ollama);
        assert_eq!(ss.model, "llama3.1");

        // Cycle provider backward with 'h' -> back to Openrouter
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE)));
        let ss = state.settings_state.as_ref().unwrap();
        assert_eq!(ss.provider, crate::config::Provider::Openrouter);
    }

    #[test]
    fn test_settings_navigate_fields() {
        let mut state = make_test_app_state();
        state.settings_state = Some(SettingsState::from_config(&state.config));

        // Start on Provider
        assert_eq!(state.settings_state.as_ref().unwrap().selected_field, SettingsField::Provider);

        // j -> Model
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)));
        assert_eq!(state.settings_state.as_ref().unwrap().selected_field, SettingsField::Model);

        // j -> BaseUrl
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)));
        assert_eq!(state.settings_state.as_ref().unwrap().selected_field, SettingsField::BaseUrl);

        // k -> Model
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE)));
        assert_eq!(state.settings_state.as_ref().unwrap().selected_field, SettingsField::Model);
    }

    #[test]
    fn test_settings_edit_model() {
        let mut state = make_test_app_state();
        state.settings_state = Some(SettingsState::from_config(&state.config));

        // Navigate to Model
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE)));
        // Enter edit mode
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE)));
        assert!(state.settings_state.as_ref().unwrap().editing);

        // Clear and type new model
        // First, select all with Home then delete
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Home, KeyModifiers::NONE)));
        // Type some chars
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE)));
        let ss = state.settings_state.as_ref().unwrap();
        assert!(ss.edit_buffer.starts_with('x'));

        // Esc discards
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        let ss = state.settings_state.as_ref().unwrap();
        assert!(!ss.editing);
        // Model should be unchanged (edit was discarded)
        assert_eq!(ss.model, "minimax/minimax-m2.5");
    }

    #[test]
    fn test_settings_save_applies_config() {
        let mut state = make_test_app_state();
        // Use a temp dir so save() doesn't fail
        state.config.project_path = std::env::temp_dir().join("codenav_test_settings_save");
        let _ = std::fs::create_dir_all(&state.config.project_path);

        state.settings_state = Some(SettingsState::from_config(&state.config));

        // Cycle provider to Ollama (next from default Openrouter)
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('l'), KeyModifiers::NONE)));
        let ss = state.settings_state.as_ref().unwrap();
        assert_eq!(ss.provider, crate::config::Provider::Ollama);

        // Save with 's'
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::NONE)));
        assert!(state.settings_state.is_none()); // Closed
        assert_eq!(state.config.ai.provider, crate::config::Provider::Ollama);
        assert_eq!(state.config.ai.model, "llama3.1");

        let _ = std::fs::remove_dir_all(std::env::temp_dir().join("codenav_test_settings_save"));
    }

    #[test]
    fn test_settings_keys_dont_leak_to_app() {
        let mut state = make_test_app_state();
        state.settings_state = Some(SettingsState::from_config(&state.config));

        // 'q' should NOT quit when settings is open
        state.handle_event(AppEvent::Key(KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE)));
        assert!(!state.should_quit);
        assert!(state.settings_state.is_some()); // Still open
    }

    #[test]
    fn test_settings_field_cycling() {
        assert_eq!(SettingsField::Provider.next(), SettingsField::Model);
        assert_eq!(SettingsField::Model.next(), SettingsField::BaseUrl);
        assert_eq!(SettingsField::BaseUrl.next(), SettingsField::Provider);
        assert_eq!(SettingsField::Provider.prev(), SettingsField::BaseUrl);
        assert_eq!(SettingsField::BaseUrl.prev(), SettingsField::Model);
    }

    #[test]
    fn test_provider_aware_error_message() {
        let mut state = make_test_app_state();
        state.config.no_ai = true;
        state.config.ai.provider = crate::config::Provider::Openai;

        state.input_buffer = "test question".to_string();
        state.input_cursor = state.input_buffer.len();
        state.submit_question();

        assert!(state.conversation[1].content.contains("OPENAI_API_KEY"));

        // Test Ollama provider (no env var)
        state.conversation.clear();
        state.config.ai.provider = crate::config::Provider::Ollama;
        state.input_buffer = "test question".to_string();
        state.input_cursor = state.input_buffer.len();
        state.submit_question();

        assert!(state.conversation[1].content.contains("Ollama"));
        assert!(!state.conversation[1].content.contains("API key"));
    }
}
