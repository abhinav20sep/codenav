mod ai;
mod analyzer;
mod app;
mod config;
mod events;
mod knowledge;
mod renderer;
mod ui;

use std::collections::HashSet;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Result;
use clap::Parser;
use ratatui::crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::prelude::CrosstermBackend;
use ratatui::Terminal;

use ai::client::create_client;
use app::AppState;
use config::Config;
use events::EventReader;
use knowledge::concept_tree::ConceptTree;
use knowledge::concepts::detect_concepts_with_flows;
use knowledge::flows::analyze_flows;
use knowledge::graph::KnowledgeGraph;
use knowledge::ordering::order_concepts;
use knowledge::storage;

#[derive(Parser)]
#[command(name = "codenav", version, about = "AI-guided codebase navigator")]
struct Cli {
    /// Project root directory
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Force rebuild knowledge graph
    #[arg(long)]
    reindex: bool,

    /// Disable AI features (no effect in Phase 1)
    #[arg(long)]
    no_ai: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    // Parse CLI
    let cli = Cli::parse();

    // Resolve project path
    let project_path = std::fs::canonicalize(&cli.path)?;
    if !project_path.is_dir() {
        anyhow::bail!("{} is not a directory", project_path.display());
    }

    // Init tracing (to file, not stdout, since we're taking over the terminal)
    let log_dir = project_path.join(".codenav");
    std::fs::create_dir_all(&log_dir)?;
    let log_file = std::fs::File::create(log_dir.join("codenav.log"))?;
    tracing_subscriber::fmt()
        .with_writer(log_file)
        .with_ansi(false)
        .init();

    tracing::info!("CodeNav starting for {}", project_path.display());

    // Load config
    let mut config = Config::load(&project_path)?;
    if cli.no_ai {
        config.no_ai = true;
    }

    // Build knowledge graph
    tracing::info!("Building knowledge graph...");
    eprintln!("Building knowledge graph for {}...", project_path.display());
    let kg = KnowledgeGraph::build_from_project(&project_path)?;
    eprintln!(
        "Knowledge graph: {} symbols, {} relationships",
        kg.node_count(),
        kg.edge_count()
    );

    // Analyze flows
    tracing::info!("Analyzing flows...");
    let flow_analysis = analyze_flows(&kg);
    eprintln!(
        "Flow analysis: {} sync flows, {} async connections, {} async flows",
        flow_analysis.sync_flows.len(),
        flow_analysis.async_connections.len(),
        flow_analysis.async_flows.len()
    );

    // Detect and order concepts (flow-based primary, Louvain fallback)
    tracing::info!("Detecting concepts...");
    let concepts = detect_concepts_with_flows(&kg, Some(&flow_analysis));
    let concepts = order_concepts(&concepts, &kg);
    eprintln!("Found {} concepts", concepts.len());

    // Save concept manifest
    let mut progress = storage::Progress::new(concepts.len(), kg.node_count());
    progress.sync_flows_total = flow_analysis.sync_flows.len();
    progress.async_flows_total = flow_analysis.async_flows.len();
    if let Err(e) = storage::save_state(&project_path, &concepts, &progress) {
        tracing::warn!("Failed to save state: {}", e);
    }

    // Load persisted visited entities
    let visited_entities = match storage::load_persisted_progress(&project_path) {
        Some(persisted) => {
            let visited = storage::resolve_visited_entities(&persisted.visited_entities, &kg);
            tracing::info!("Restored {} visited entities from previous session", visited.len());
            visited
        }
        None => HashSet::new(),
    };

    // Setup terminal
    enable_raw_mode()?;
    let mut stdout = std::io::stdout();
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    // Attempt AI concept tree generation (or load cached)
    let ai_tree = if config.ai_available() {
        // Try loading cached tree first
        match ConceptTree::load(&project_path) {
            Some(tree) if !cli.reindex => {
                eprintln!("Loaded cached AI concept tree ({} nodes)", tree.nodes.len());
                Some(tree)
            }
            _ => {
                // Generate with AI
                if let Some(client) = create_client(&config) {
                    eprintln!("Generating AI concept tree...");
                    match ai::tree_gen::generate_concept_tree(
                        &*client, &concepts, &kg, &flow_analysis,
                    )
                    .await
                    {
                        Ok(tree) => {
                            if let Err(e) = tree.save(&project_path) {
                                tracing::warn!("Failed to cache AI concept tree: {}", e);
                            }
                            eprintln!("AI concept tree: {} nodes", tree.nodes.len());
                            Some(tree)
                        }
                        Err(e) => {
                            eprintln!("AI tree generation failed: {}, using heuristic tree", e);
                            tracing::warn!("AI tree generation failed: {}", e);
                            None
                        }
                    }
                } else {
                    None
                }
            }
        }
    } else {
        None
    };

    // Build app state
    let mut state = AppState::new(
        project_path,
        kg,
        concepts,
        Some(flow_analysis),
        config,
        visited_entities,
    );

    // Override concept tree if AI generated one
    if let Some(tree) = ai_tree {
        state.concept_tree_state = Some(app::ConceptTreeState::new(tree));
    }

    // Merge previously saved dynamic nodes back into the tree
    if let Some(dynamic) = knowledge::concept_tree::DynamicNodes::load(&state.project_path) {
        if let Some(ref mut ct_state) = state.concept_tree_state {
            let count_before = ct_state.tree.nodes.len();
            ct_state.tree.merge_dynamic_nodes(&dynamic);
            let added = ct_state.tree.nodes.len() - count_before;
            if added > 0 {
                tracing::info!("Restored {} dynamic concept nodes from previous session", added);
            }
        }
    }

    // Spawn event reader
    let mut events = EventReader::new(Duration::from_millis(250));

    // Main loop
    loop {
        // Poll for AI responses
        state.poll_ai_response();

        // Draw
        terminal.draw(|frame| {
            ui::draw(frame, &state);
        })?;

        // Wait for event
        if let Some(event) = events.next().await {
            state.handle_event(event);
        }

        if state.should_quit {
            break;
        }
    }

    // Save concept tree (including dynamic nodes) before quitting
    if let Some(ref ct_state) = state.concept_tree_state {
        if let Err(e) = ct_state.tree.save(&state.project_path) {
            tracing::warn!("Failed to save concept tree: {}", e);
        }
        if let Err(e) = knowledge::concept_tree::DynamicNodes::save(
            &state.project_path,
            &ct_state.tree,
        ) {
            tracing::warn!("Failed to save dynamic nodes: {}", e);
        }
    }

    // Save AI caches before quitting
    if let Err(e) = state.explanation_cache.save(&state.project_path) {
        tracing::warn!("Failed to save explanation cache: {}", e);
    }
    if let Err(e) = state.diagram_cache.save(&state.project_path) {
        tracing::warn!("Failed to save diagram cache: {}", e);
    }

    // Save progress (visited entities) before quitting
    if let Err(e) = storage::save_full_progress(
        &state.project_path,
        &state.progress,
        &state.visited_entities,
        &state.knowledge_graph,
    ) {
        tracing::warn!("Failed to save progress: {}", e);
    }

    // Restore terminal
    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    terminal.show_cursor()?;

    tracing::info!("CodeNav exiting cleanly");
    Ok(())
}
