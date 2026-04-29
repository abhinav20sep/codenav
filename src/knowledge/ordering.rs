use std::collections::{HashMap, HashSet};

use petgraph::graph::DiGraph;
use petgraph::graph::NodeIndex;

use super::concepts::{Concept, ConceptId};
use super::graph::KnowledgeGraph;
use crate::analyzer::symbols::RelationKind;

/// Order concepts topologically: foundation concepts (depended upon) come first.
///
/// Builds a concept-level dependency graph: concept A depends on B if any entity
/// in A calls/references an entity in B. Handles cycles via SCC merging.
pub fn order_concepts(concepts: &[Concept], kg: &KnowledgeGraph) -> Vec<Concept> {
    if concepts.is_empty() {
        return Vec::new();
    }

    // Build entity_id -> concept_id lookup
    let mut entity_to_concept: HashMap<usize, ConceptId> = HashMap::new();
    for concept in concepts {
        for &eid in &concept.entity_ids {
            entity_to_concept.insert(eid, concept.id);
        }
    }

    // Build concept dependency graph
    let mut concept_graph: DiGraph<ConceptId, ()> = DiGraph::new();
    let mut concept_nodes: HashMap<ConceptId, NodeIndex> = HashMap::new();

    for concept in concepts {
        let idx = concept_graph.add_node(concept.id);
        concept_nodes.insert(concept.id, idx);
    }

    // Add edges: concept A -> concept B if A depends on (calls into) B
    use petgraph::visit::EdgeRef;
    for edge in kg.graph.edge_references() {
        let weight = edge.weight();
        // Only consider dependency-creating relations
        if !matches!(weight, RelationKind::Calls | RelationKind::Imports | RelationKind::Implements) {
            continue;
        }

        let source_entity = kg.graph.node_weight(edge.source());
        let target_entity = kg.graph.node_weight(edge.target());

        if let (Some(src), Some(tgt)) = (source_entity, target_entity) {
            let src_concept = entity_to_concept.get(&src.symbol.id);
            let tgt_concept = entity_to_concept.get(&tgt.symbol.id);

            if let (Some(&sc), Some(&tc)) = (src_concept, tgt_concept) {
                if sc != tc {
                    if let (Some(&sc_idx), Some(&tc_idx)) =
                        (concept_nodes.get(&sc), concept_nodes.get(&tc))
                    {
                        // sc depends on tc, so tc should come first
                        // Edge: tc -> sc (tc is a prerequisite of sc)
                        concept_graph.add_edge(tc_idx, sc_idx, ());
                    }
                }
            }
        }
    }

    // Handle cycles with SCC
    let sccs = petgraph::algo::kosaraju_scc(&concept_graph);

    // Merge SCC members and produce ordering
    // SCCs from kosaraju are in reverse topological order
    let mut ordered: Vec<Concept> = Vec::new();
    let mut seen_concepts: HashSet<ConceptId> = HashSet::new();

    for scc in sccs.iter().rev() {
        let concept_ids_in_scc: Vec<ConceptId> = scc
            .iter()
            .filter_map(|&idx| concept_graph.node_weight(idx).copied())
            .collect();

        if concept_ids_in_scc.len() == 1 {
            // Single concept, no cycle
            let cid = concept_ids_in_scc[0];
            if !seen_concepts.contains(&cid) {
                if let Some(c) = concepts.iter().find(|c| c.id == cid) {
                    ordered.push(c.clone());
                    seen_concepts.insert(cid);
                }
            }
        } else {
            // Merge cyclic concepts into one
            let mut merged_entity_ids = Vec::new();
            let mut merged_file_paths = Vec::new();
            let mut merged_names = Vec::new();

            for &cid in &concept_ids_in_scc {
                if seen_concepts.contains(&cid) {
                    continue;
                }
                if let Some(c) = concepts.iter().find(|c| c.id == cid) {
                    merged_entity_ids.extend(c.entity_ids.iter().copied());
                    merged_file_paths.extend(c.file_paths.iter().cloned());
                    merged_names.push(c.name.clone());
                    seen_concepts.insert(cid);
                }
            }

            if !merged_entity_ids.is_empty() {
                merged_file_paths.sort();
                merged_file_paths.dedup();

                let name = if merged_names.len() <= 3 {
                    merged_names.join("+")
                } else {
                    format!("{}+{} more", merged_names[0], merged_names.len() - 1)
                };

                ordered.push(Concept {
                    id: ordered.len(),
                    name,
                    entity_ids: merged_entity_ids,
                    file_paths: merged_file_paths,
                });
            }
        }
    }

    // Re-assign sequential IDs
    for (i, c) in ordered.iter_mut().enumerate() {
        c.id = i;
    }

    ordered
}
