use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::entities::EntityId;
use super::flows::FlowAnalysis;
use super::graph::KnowledgeGraph;

pub type ConceptId = usize;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Concept {
    pub id: ConceptId,
    pub name: String,
    pub entity_ids: Vec<EntityId>,
    pub file_paths: Vec<PathBuf>,
}

/// Convenience wrapper: detect concepts without pre-computed flow analysis.
/// Uses Louvain → file-based fallback chain only.
#[allow(dead_code)]
pub fn detect_concepts(kg: &KnowledgeGraph) -> Vec<Concept> {
    detect_concepts_with_flows(kg, None)
}

/// Detect concepts, optionally using pre-computed flow analysis.
///
/// If `flow_analysis` is provided, tries flow-based detection first.
/// Falls through: flow-based → Louvain → file-based.
pub fn detect_concepts_with_flows(
    kg: &KnowledgeGraph,
    flow_analysis: Option<&FlowAnalysis>,
) -> Vec<Concept> {
    // Try flow-based first
    if let Some(fa) = flow_analysis {
        let concepts = detect_concepts_from_flows(kg, fa);
        if !concepts.is_empty() {
            tracing::info!("Using flow-based concept detection ({} concepts)", concepts.len());
            return concepts;
        }
        tracing::info!("Flow-based detection produced no concepts, falling back to Louvain");
    }

    // Try Louvain
    match detect_concepts_louvain(kg) {
        Ok(concepts) if !concepts.is_empty() => {
            tracing::info!("Using Louvain concept detection ({} concepts)", concepts.len());
            concepts
        }
        Ok(_) => {
            tracing::info!("Louvain returned no communities, falling back to file-based grouping");
            detect_concepts_by_file(kg)
        }
        Err(e) => {
            tracing::warn!("Louvain community detection failed: {}, using file-based fallback", e);
            detect_concepts_by_file(kg)
        }
    }
}

/// Detect concepts from flow analysis: each AsyncFlow becomes a Concept.
fn detect_concepts_from_flows(kg: &KnowledgeGraph, fa: &FlowAnalysis) -> Vec<Concept> {
    if fa.async_flows.is_empty() {
        return Vec::new();
    }

    // Build FlowId → SyncFlow lookup
    let flow_by_id: HashMap<usize, &super::flows::SyncFlow> = fa
        .sync_flows
        .iter()
        .map(|f| (f.id, f))
        .collect();

    let mut concepts = Vec::new();

    for async_flow in &fa.async_flows {
        // Collect all unique symbol IDs across this async flow's sync flows
        let mut entity_ids: Vec<EntityId> = Vec::new();
        let mut seen_ids: HashSet<EntityId> = HashSet::new();

        for &flow_id in &async_flow.sync_flows {
            if let Some(sync_flow) = flow_by_id.get(&flow_id) {
                for &sym_id in &sync_flow.nodes {
                    if seen_ids.insert(sym_id) {
                        entity_ids.push(sym_id);
                    }
                }
            }
        }

        if entity_ids.is_empty() {
            continue;
        }

        let file_paths = collect_file_paths(kg, &entity_ids);
        let name = generate_concept_name(kg, &entity_ids, &file_paths);

        concepts.push(Concept {
            id: concepts.len(),
            name,
            entity_ids,
            file_paths,
        });
    }

    concepts
}

fn detect_concepts_louvain(kg: &KnowledgeGraph) -> anyhow::Result<Vec<Concept>> {
    // Build an undirected graphina graph from our petgraph
    // Nodes: each entity gets a node, keyed by its petgraph NodeIndex
    let mut g_graph: graphina::core::types::Graph<usize, f64> =
        graphina::core::types::Graph::new();

    // Map petgraph NodeIndex -> graphina NodeId
    let mut pg_to_gn: HashMap<petgraph::graph::NodeIndex, graphina::core::types::NodeId> =
        HashMap::new();
    // Map graphina NodeId -> entity's SymbolId
    let mut gn_to_entity: HashMap<usize, EntityId> = HashMap::new();

    for entity in kg.all_entities() {
        let pg_idx = match entity.node_index {
            Some(idx) => idx,
            None => continue,
        };
        let gn_id = g_graph.add_node(entity.symbol.id);
        pg_to_gn.insert(pg_idx, gn_id);
        gn_to_entity.insert(gn_id.index(), entity.symbol.id);
    }

    // Add edges (undirected, weight 1.0 for each relationship)
    use petgraph::visit::EdgeRef;
    for edge in kg.graph.edge_references() {
        let source = edge.source();
        let target = edge.target();
        if let (Some(&gn_source), Some(&gn_target)) = (pg_to_gn.get(&source), pg_to_gn.get(&target))
        {
            g_graph.add_edge(gn_source, gn_target, 1.0);
        }
    }

    // Run Louvain
    let communities = graphina::community::louvain::louvain(&g_graph, Some(42))?;

    // Convert communities to concepts
    let mut concepts = Vec::new();
    for (i, community) in communities.iter().enumerate() {
        let entity_ids: Vec<EntityId> = community
            .iter()
            .filter_map(|nid| gn_to_entity.get(&nid.index()).copied())
            .collect();

        if entity_ids.is_empty() {
            continue;
        }

        let file_paths = collect_file_paths(kg, &entity_ids);
        let name = generate_concept_name(kg, &entity_ids, &file_paths);

        concepts.push(Concept {
            id: i,
            name,
            entity_ids,
            file_paths,
        });
    }

    Ok(concepts)
}

/// Fallback: group entities by file path, one concept per file.
fn detect_concepts_by_file(kg: &KnowledgeGraph) -> Vec<Concept> {
    let mut file_groups: HashMap<PathBuf, Vec<EntityId>> = HashMap::new();

    for entity in kg.all_entities() {
        file_groups
            .entry(entity.symbol.file_path.clone())
            .or_default()
            .push(entity.symbol.id);
    }

    let mut concepts: Vec<Concept> = file_groups
        .into_iter()
        .enumerate()
        .map(|(i, (path, entity_ids))| {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| format!("concept_{}", i));
            let file_paths = vec![path];
            Concept {
                id: i,
                name,
                entity_ids,
                file_paths,
            }
        })
        .collect();

    // Sort by name for stability
    concepts.sort_by(|a, b| a.name.cmp(&b.name));

    // Re-assign IDs after sorting
    for (i, c) in concepts.iter_mut().enumerate() {
        c.id = i;
    }

    concepts
}

fn collect_file_paths(kg: &KnowledgeGraph, entity_ids: &[EntityId]) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = entity_ids
        .iter()
        .filter_map(|id| kg.entity_by_id(*id))
        .map(|e| e.symbol.file_path.clone())
        .collect();
    paths.sort();
    paths.dedup();
    paths
}

fn generate_concept_name(
    kg: &KnowledgeGraph,
    entity_ids: &[EntityId],
    file_paths: &[PathBuf],
) -> String {
    // Strategy: use the most common module/file stem among entities
    let mut stem_counts: HashMap<String, usize> = HashMap::new();
    for path in file_paths {
        if let Some(stem) = path.file_stem() {
            *stem_counts
                .entry(stem.to_string_lossy().to_string())
                .or_default() += 1;
        }
    }

    // Also count symbol name prefixes (first word before underscore)
    let mut prefix_counts: HashMap<String, usize> = HashMap::new();
    for id in entity_ids {
        if let Some(entity) = kg.entity_by_id(*id) {
            let prefix = entity
                .symbol
                .name
                .split('_')
                .next()
                .unwrap_or(&entity.symbol.name)
                .to_string();
            if !prefix.is_empty() && prefix.len() > 1 {
                *prefix_counts.entry(prefix).or_default() += 1;
            }
        }
    }

    // Pick the stem with highest count, or fall back to prefix
    let best_stem = stem_counts
        .iter()
        .max_by_key(|(_, &count)| count)
        .map(|(name, _)| name.clone());

    let best_prefix = prefix_counts
        .iter()
        .max_by_key(|(_, &count)| count)
        .map(|(name, _)| name.clone());

    // Prefer file stem if it's meaningful (not just "mod" or "lib")
    match best_stem {
        Some(ref stem) if stem != "mod" && stem != "lib" && stem != "main" => stem.clone(),
        _ => best_prefix.unwrap_or_else(|| "unnamed".to_string()),
    }
}
