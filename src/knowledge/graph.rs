use anyhow::Result;
use petgraph::graph::{DiGraph, NodeIndex};
use petgraph::visit::EdgeRef;
use std::collections::HashMap;
use std::path::Path;
use walkdir::WalkDir;

use crate::analyzer::symbols::{FieldAccess, RelationKind, Symbol, SymbolId};
use crate::analyzer::tree_sitter as ts;

use super::entities::Entity;

#[derive(Debug)]
pub struct KnowledgeGraph {
    pub graph: DiGraph<Entity, RelationKind>,
    /// Maps SymbolId -> NodeIndex for quick lookup
    id_to_node: HashMap<SymbolId, NodeIndex>,
    /// Field accesses (reads/writes) detected across all files
    pub field_accesses: Vec<FieldAccess>,
}

impl KnowledgeGraph {
    /// Create an empty knowledge graph (for testing).
    #[cfg(test)]
    pub fn empty() -> Self {
        Self {
            graph: DiGraph::new(),
            id_to_node: HashMap::new(),
            field_accesses: Vec::new(),
        }
    }

    pub fn build_from_project(project_path: &Path) -> Result<Self> {
        let mut all_symbols: Vec<Symbol> = Vec::new();

        // Walk directory, parse all .rs files
        let rs_files: Vec<_> = WalkDir::new(project_path)
            .into_iter()
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.file_type().is_file()
                    && e.path().extension().is_some_and(|ext| ext == "rs")
                    && !e.path().components().any(|c| {
                        let s = c.as_os_str().to_string_lossy();
                        s == "target" || s.starts_with('.')
                    })
            })
            .map(|e| e.into_path())
            .collect();

        for file_path in &rs_files {
            let offset = all_symbols.len();
            match ts::parse_file(file_path, offset) {
                Ok(symbols) => all_symbols.extend(symbols),
                Err(e) => {
                    tracing::warn!("Failed to parse {}: {}", file_path.display(), e);
                }
            }
        }

        // Build graph
        let mut graph = DiGraph::new();
        let mut id_to_node = HashMap::new();

        // Add nodes
        for symbol in &all_symbols {
            let mut entity = Entity::new(symbol.clone());
            let idx = graph.add_node(entity.clone());
            entity.node_index = Some(idx);
            // Update the node weight with the index
            graph[idx].node_index = Some(idx);
            id_to_node.insert(symbol.id, idx);
        }

        // Extract edges and field accesses (single parse pass per file)
        let mut field_accesses = Vec::new();
        for file_path in &rs_files {
            match ts::extract_relations_and_field_accesses(&all_symbols, file_path) {
                Ok((relations, fa)) => {
                    for rel in relations {
                        if let (Some(&from_idx), Some(&to_idx)) =
                            (id_to_node.get(&rel.from), id_to_node.get(&rel.to))
                        {
                            graph.add_edge(from_idx, to_idx, rel.kind);
                        }
                    }
                    field_accesses.extend(fa);
                }
                Err(e) => {
                    tracing::warn!(
                        "Failed to extract relations from {}: {}",
                        file_path.display(),
                        e
                    );
                }
            }
        }

        tracing::info!(
            "Knowledge graph built: {} nodes, {} edges, {} field accesses",
            graph.node_count(),
            graph.edge_count(),
            field_accesses.len()
        );

        Ok(Self {
            graph,
            id_to_node,
            field_accesses,
        })
    }

    pub fn entity_by_id(&self, id: SymbolId) -> Option<&Entity> {
        self.id_to_node
            .get(&id)
            .and_then(|idx| self.graph.node_weight(*idx))
    }

    pub fn node_index_by_id(&self, id: SymbolId) -> Option<NodeIndex> {
        self.id_to_node.get(&id).copied()
    }

    pub fn all_entities(&self) -> Vec<&Entity> {
        self.graph.node_weights().collect()
    }

    pub fn node_count(&self) -> usize {
        self.graph.node_count()
    }

    pub fn edge_count(&self) -> usize {
        self.graph.edge_count()
    }

    #[allow(dead_code)]
    pub fn neighbors(&self, id: SymbolId) -> Vec<&Entity> {
        let Some(&idx) = self.id_to_node.get(&id) else {
            return Vec::new();
        };
        self.graph
            .neighbors(idx)
            .filter_map(|n| self.graph.node_weight(n))
            .collect()
    }

    pub fn callers_of(&self, id: SymbolId) -> Vec<&Entity> {
        let Some(&idx) = self.id_to_node.get(&id) else {
            return Vec::new();
        };
        use petgraph::Direction;
        self.graph
            .edges_directed(idx, Direction::Incoming)
            .filter(|e| *e.weight() == RelationKind::Calls)
            .filter_map(|e| self.graph.node_weight(e.source()))
            .collect()
    }

    pub fn callees_of(&self, id: SymbolId) -> Vec<&Entity> {
        let Some(&idx) = self.id_to_node.get(&id) else {
            return Vec::new();
        };
        self.graph
            .edges(idx)
            .filter(|e| *e.weight() == RelationKind::Calls)
            .filter_map(|e| self.graph.node_weight(e.target()))
            .collect()
    }

    pub fn symbols_in_file(&self, file_path: &Path) -> Vec<&Entity> {
        self.graph
            .node_weights()
            .filter(|e| e.symbol.file_path == file_path)
            .collect()
    }
}
