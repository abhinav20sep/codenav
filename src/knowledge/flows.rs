use std::collections::{HashMap, HashSet};

use petgraph::visit::EdgeRef;
use serde::{Deserialize, Serialize};

use crate::analyzer::symbols::{FieldAccess, RelationKind, SymbolId, SymbolKind};

use super::graph::KnowledgeGraph;

pub type FlowId = usize;

const MAX_REACHABLE_NODES: usize = 50;

// ---------------------------------------------------------------------------
// Data structures
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncFlow {
    pub id: FlowId,
    pub entry_point: SymbolId,
    /// BFS-ordered: entry point first, then breadth-first discovered callees.
    pub nodes: Vec<SymbolId>,
    /// True if any callee was reachable via multiple paths (diamond) or
    /// a back-edge was encountered (cycle). BFS cannot distinguish the two.
    pub has_reconvergence: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsyncConnection {
    pub write_flow: FlowId,
    pub write_symbol: SymbolId,
    pub read_flow: FlowId,
    pub read_symbol: SymbolId,
    /// Canonical key, e.g. "KnowledgeGraph.graph"
    pub field: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AsyncFlow {
    pub id: usize,
    pub sync_flows: Vec<FlowId>,
    pub connections: Vec<AsyncConnection>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowAnalysis {
    pub sync_flows: Vec<SyncFlow>,
    pub async_connections: Vec<AsyncConnection>,
    pub async_flows: Vec<AsyncFlow>,
}

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

pub fn analyze_flows(kg: &KnowledgeGraph) -> FlowAnalysis {
    let sync_flows = extract_sync_flows(kg);
    let async_connections = detect_async_connections(kg, &sync_flows);
    let async_flows = assemble_async_flows(&sync_flows, &async_connections);

    tracing::info!(
        "Flow analysis: {} sync flows, {} async connections, {} async flows",
        sync_flows.len(),
        async_connections.len(),
        async_flows.len()
    );

    FlowAnalysis {
        sync_flows,
        async_connections,
        async_flows,
    }
}

// ---------------------------------------------------------------------------
// Sync flow extraction
// ---------------------------------------------------------------------------

/// Identify entry points: functions with no incoming `Calls` edges.
/// Also always includes `main` if present.
fn find_entry_points(kg: &KnowledgeGraph) -> Vec<SymbolId> {
    // Collect all function symbol IDs
    let functions: Vec<SymbolId> = kg
        .all_entities()
        .iter()
        .filter(|e| e.symbol.kind == SymbolKind::Function)
        .map(|e| e.symbol.id)
        .collect();

    // Collect functions that have incoming Calls edges
    let mut has_callers: HashSet<SymbolId> = HashSet::new();
    for edge in kg.graph.edge_references() {
        if *edge.weight() == RelationKind::Calls {
            if let Some(target) = kg.graph.node_weight(edge.target()) {
                has_callers.insert(target.symbol.id);
            }
        }
    }

    let mut entry_points: Vec<SymbolId> = functions
        .iter()
        .filter(|id| !has_callers.contains(id))
        .copied()
        .collect();

    // Ensure `main` is always an entry point
    for entity in kg.all_entities() {
        if entity.symbol.kind == SymbolKind::Function
            && entity.symbol.name == "main"
            && !entry_points.contains(&entity.symbol.id)
        {
            entry_points.push(entity.symbol.id);
        }
    }

    entry_points
}

/// Extract sync flows: one per entry point, containing ALL reachable symbols.
///
/// Each sync flow represents the complete call subgraph reachable from an entry
/// point. Nodes are ordered BFS-first (entry point first, then breadth-first
/// callees). Cycles are detected and flagged but do not prevent traversal.
fn extract_sync_flows(kg: &KnowledgeGraph) -> Vec<SyncFlow> {
    let entry_points = find_entry_points(kg);
    let mut all_flows = Vec::new();

    for (flow_id, &entry) in entry_points.iter().enumerate() {
        let mut visited: HashSet<SymbolId> = HashSet::new();
        let mut nodes: Vec<SymbolId> = Vec::new();
        let mut queue = std::collections::VecDeque::new();
        let mut has_reconvergence = false;

        queue.push_back(entry);
        visited.insert(entry);

        while let Some(current) = queue.pop_front() {
            nodes.push(current);

            if nodes.len() > MAX_REACHABLE_NODES {
                tracing::warn!(
                    "Reachability from entry {} exceeded {} nodes, truncating",
                    entry,
                    MAX_REACHABLE_NODES
                );
                break;
            }

            let callees: Vec<SymbolId> = kg
                .callees_of(current)
                .iter()
                .map(|e| e.symbol.id)
                .collect();

            for callee in callees {
                if !visited.insert(callee) {
                    // Already visited — cycle or diamond
                    has_reconvergence = true;
                    continue;
                }
                queue.push_back(callee);
            }
        }

        if !nodes.is_empty() {
            all_flows.push(SyncFlow {
                id: flow_id,
                entry_point: entry,
                nodes,
                has_reconvergence,
            });
        }
    }

    all_flows
}

// ---------------------------------------------------------------------------
// Async connection detection
// ---------------------------------------------------------------------------

/// Normalize a field access into a canonical key like "TypeName.field_name".
///
/// For `self.field` inside an `impl Foo`, resolves to `"Foo.field"`.
/// Returns `None` if the receiver can't be resolved to a concrete type
/// (we skip `?.field` to avoid false positives).
fn normalize_field_key(
    access: &FieldAccess,
    kg: &KnowledgeGraph,
) -> Option<String> {
    if access.receiver == "self" {
        // Find the impl block that contains this function via Contains edges.
        // Only produce a key when we can resolve to a concrete type name.
        // Unresolvable self → None (skip to avoid false positives).
        resolve_self_type(access.symbol_id, kg)
            .map(|type_name| format!("{}.{}", type_name, access.field_name))
    } else {
        // Variable-based receivers (e.g., `config.theme`) are too unreliable
        // for cross-flow matching — different functions may have entirely
        // different `config` variables that just share a name. Skip these
        // to avoid massive false-positive async connections.
        None
    }
}

/// Given a function's SymbolId, find the type name of the impl block containing it.
/// Walks incoming `Contains` edges to find an `Impl` parent, then extracts the type.
fn resolve_self_type(func_id: SymbolId, kg: &KnowledgeGraph) -> Option<String> {
    let func_idx = kg.node_index_by_id(func_id)?;

    for edge in kg.graph.edges_directed(func_idx, petgraph::Direction::Incoming) {
        if *edge.weight() == RelationKind::Contains {
            let parent = kg.graph.node_weight(edge.source())?;
            if parent.symbol.kind == SymbolKind::Impl {
                // Impl name is like "impl Foo" or "impl Trait for Foo"
                // Extract the concrete type (last word)
                let name = &parent.symbol.name;
                let type_name = name
                    .rsplit_once(' ')
                    .map(|(_, t)| t)
                    .unwrap_or(name);
                return Some(type_name.to_string());
            }
        }
    }

    None
}

/// Build a mapping from SymbolId → set of FlowIds that contain it.
fn build_symbol_to_flows(sync_flows: &[SyncFlow]) -> HashMap<SymbolId, HashSet<FlowId>> {
    let mut map: HashMap<SymbolId, HashSet<FlowId>> = HashMap::new();
    for flow in sync_flows {
        for &sym in &flow.nodes {
            map.entry(sym).or_default().insert(flow.id);
        }
    }
    map
}

fn detect_async_connections(
    kg: &KnowledgeGraph,
    sync_flows: &[SyncFlow],
) -> Vec<AsyncConnection> {
    let symbol_to_flows = build_symbol_to_flows(sync_flows);

    // Group field accesses by canonical key
    let mut writes_by_field: HashMap<String, Vec<&FieldAccess>> = HashMap::new();
    let mut reads_by_field: HashMap<String, Vec<&FieldAccess>> = HashMap::new();

    for access in &kg.field_accesses {
        if let Some(key) = normalize_field_key(access, kg) {
            if access.is_write {
                writes_by_field.entry(key).or_default().push(access);
            } else {
                reads_by_field.entry(key).or_default().push(access);
            }
        }
    }

    let mut connections = Vec::new();
    let mut seen: HashSet<(FlowId, FlowId, String)> = HashSet::new();

    // For each field with both writes and reads, create cross-flow connections
    for (field_key, writers) in &writes_by_field {
        let readers = match reads_by_field.get(field_key) {
            Some(r) => r,
            None => continue,
        };

        for writer in writers {
            let write_flows = match symbol_to_flows.get(&writer.symbol_id) {
                Some(f) => f,
                None => continue,
            };

            for reader in readers {
                let read_flows = match symbol_to_flows.get(&reader.symbol_id) {
                    Some(f) => f,
                    None => continue,
                };

                // Create connections between different flows only
                for &wf in write_flows {
                    for &rf in read_flows {
                        if wf == rf {
                            continue; // Same flow = internal, not async
                        }

                        let dedup_key = (wf, rf, field_key.clone());
                        if seen.contains(&dedup_key) {
                            continue;
                        }
                        seen.insert(dedup_key);

                        connections.push(AsyncConnection {
                            write_flow: wf,
                            write_symbol: writer.symbol_id,
                            read_flow: rf,
                            read_symbol: reader.symbol_id,
                            field: field_key.clone(),
                        });
                    }
                }
            }
        }
    }

    connections
}

// ---------------------------------------------------------------------------
// Async flow assembly (Union-Find)
// ---------------------------------------------------------------------------

struct UnionFind {
    parent: Vec<usize>,
    rank: Vec<usize>,
}

impl UnionFind {
    fn new(n: usize) -> Self {
        Self {
            parent: (0..n).collect(),
            rank: vec![0; n],
        }
    }

    fn find(&mut self, x: usize) -> usize {
        if self.parent[x] != x {
            self.parent[x] = self.find(self.parent[x]);
        }
        self.parent[x]
    }

    fn union(&mut self, x: usize, y: usize) {
        let rx = self.find(x);
        let ry = self.find(y);
        if rx == ry {
            return;
        }
        if self.rank[rx] < self.rank[ry] {
            self.parent[rx] = ry;
        } else if self.rank[rx] > self.rank[ry] {
            self.parent[ry] = rx;
        } else {
            self.parent[ry] = rx;
            self.rank[rx] += 1;
        }
    }
}

fn assemble_async_flows(
    sync_flows: &[SyncFlow],
    async_connections: &[AsyncConnection],
) -> Vec<AsyncFlow> {
    if sync_flows.is_empty() {
        return Vec::new();
    }

    // Map FlowId → index in sync_flows vec (they should be sequential but be safe)
    let flow_id_to_idx: HashMap<FlowId, usize> = sync_flows
        .iter()
        .enumerate()
        .map(|(i, f)| (f.id, i))
        .collect();

    let n = sync_flows.len();
    let mut uf = UnionFind::new(n);

    // Union flows connected by async connections
    for conn in async_connections {
        if let (Some(&wi), Some(&ri)) =
            (flow_id_to_idx.get(&conn.write_flow), flow_id_to_idx.get(&conn.read_flow))
        {
            uf.union(wi, ri);
        }
    }

    // Group sync flows by their root in the union-find
    let mut components: HashMap<usize, Vec<FlowId>> = HashMap::new();
    for (i, flow) in sync_flows.iter().enumerate() {
        let root = uf.find(i);
        components.entry(root).or_default().push(flow.id);
    }

    // Build a quick FlowId set per component for filtering connections
    let mut async_flows: Vec<AsyncFlow> = Vec::new();
    let mut component_list: Vec<(usize, Vec<FlowId>)> = components.into_iter().collect();
    component_list.sort_by_key(|(root, _)| *root);

    for (id, (_, flow_ids)) in component_list.into_iter().enumerate() {
        let flow_set: HashSet<FlowId> = flow_ids.iter().copied().collect();

        let conns: Vec<AsyncConnection> = async_connections
            .iter()
            .filter(|c| flow_set.contains(&c.write_flow) && flow_set.contains(&c.read_flow))
            .cloned()
            .collect();

        async_flows.push(AsyncFlow {
            id,
            sync_flows: flow_ids,
            connections: conns,
        });
    }

    async_flows
}
