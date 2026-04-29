use std::collections::HashSet;

use crate::knowledge::entities::EntityId;
use crate::knowledge::flows::{FlowAnalysis, SyncFlow};
use crate::knowledge::graph::KnowledgeGraph;

/// Generate an ASCII box-drawing flow diagram for a set of entity IDs.
/// Returns lines of the diagram.
#[allow(dead_code)]
pub fn render_ascii_flow(
    entity_ids: &[EntityId],
    kg: &KnowledgeGraph,
    flow_analysis: Option<&FlowAnalysis>,
) -> Vec<String> {
    let entity_set: HashSet<EntityId> = entity_ids.iter().copied().collect();
    let fa = match flow_analysis {
        Some(fa) => fa,
        None => return vec!["(no flow data)".to_string()],
    };

    // Find sync flows whose entry point is in entity_set
    let relevant_flows: Vec<&SyncFlow> = fa
        .sync_flows
        .iter()
        .filter(|f| entity_set.contains(&f.entry_point))
        .collect();

    if relevant_flows.is_empty() {
        return vec!["(no sync flows)".to_string()];
    }

    let mut lines = Vec::new();

    for flow in &relevant_flows {
        let flow_lines = render_single_flow(flow, &entity_set, kg);
        lines.extend(flow_lines);
        lines.push(String::new());
    }

    // Remove trailing empty line
    if lines.last().map_or(false, |l| l.is_empty()) {
        lines.pop();
    }

    lines
}

/// Render a single sync flow as a vertical chain of boxes.
#[allow(dead_code)]
fn render_single_flow(
    flow: &SyncFlow,
    entity_set: &HashSet<EntityId>,
    kg: &KnowledgeGraph,
) -> Vec<String> {
    // Collect names of nodes in this flow that are in our entity set
    let names: Vec<String> = flow
        .nodes
        .iter()
        .filter(|id| entity_set.contains(id))
        .filter_map(|&id| kg.entity_by_id(id).map(|e| e.symbol.name.clone()))
        .collect();

    if names.is_empty() {
        return Vec::new();
    }

    // Simple vertical box chain
    let max_width = names.iter().map(|n| n.len()).max().unwrap_or(0);
    let box_width = max_width + 2; // padding

    let mut lines = Vec::new();

    for (i, name) in names.iter().enumerate() {
        // Top border
        lines.push(format!("┌{}┐", "─".repeat(box_width)));
        // Name centered
        let padding_left = (box_width - name.len()) / 2;
        let padding_right = box_width - name.len() - padding_left;
        lines.push(format!(
            "│{}{}{}│",
            " ".repeat(padding_left),
            name,
            " ".repeat(padding_right)
        ));
        // Bottom border
        lines.push(format!("└{}┘", "─".repeat(box_width)));

        // Arrow to next if not last
        if i + 1 < names.len() {
            let arrow_pos = box_width / 2;
            lines.push(format!("{}│", " ".repeat(arrow_pos)));
            lines.push(format!("{}▼", " ".repeat(arrow_pos)));
        }
    }

    lines
}

/// Generate mermaid source from flow data (deterministic, no AI needed).
pub fn generate_mermaid(
    entity_ids: &[EntityId],
    kg: &KnowledgeGraph,
    flow_analysis: Option<&FlowAnalysis>,
) -> String {
    let entity_set: HashSet<EntityId> = entity_ids.iter().copied().collect();
    let mut mermaid = String::from("graph TD\n");

    let fa = match flow_analysis {
        Some(fa) => fa,
        None => return mermaid,
    };

    // Add nodes and edges from sync flows
    for flow in &fa.sync_flows {
        if !entity_set.contains(&flow.entry_point) {
            continue;
        }

        let relevant_nodes: Vec<(EntityId, String)> = flow
            .nodes
            .iter()
            .filter(|id| entity_set.contains(id))
            .filter_map(|&id| {
                kg.entity_by_id(id)
                    .map(|e| (id, e.symbol.name.clone()))
            })
            .collect();

        for window in relevant_nodes.windows(2) {
            let (from_id, from_name) = &window[0];
            let (to_id, to_name) = &window[1];
            mermaid.push_str(&format!(
                "    {}[\"{}\"] --> {}[\"{}\"]\n",
                from_id, from_name, to_id, to_name
            ));
        }
    }

    // Add async connections
    for conn in &fa.async_connections {
        if entity_set.contains(&conn.write_symbol) || entity_set.contains(&conn.read_symbol) {
            let writer_name = kg
                .entity_by_id(conn.write_symbol)
                .map(|e| e.symbol.name.as_str())
                .unwrap_or("?");
            let reader_name = kg
                .entity_by_id(conn.read_symbol)
                .map(|e| e.symbol.name.as_str())
                .unwrap_or("?");
            mermaid.push_str(&format!(
                "    {}[\"{}\"] -.->|\"{}\"| {}[\"{}\"]\n",
                conn.write_symbol, writer_name, conn.field, conn.read_symbol, reader_name
            ));
        }
    }

    mermaid
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::flows::{FlowAnalysis, SyncFlow};

    #[test]
    fn test_render_ascii_flow_no_flow_data() {
        let kg = KnowledgeGraph::empty();
        let result = render_ascii_flow(&[1, 2], &kg, None);
        assert_eq!(result, vec!["(no flow data)"]);
    }

    #[test]
    fn test_render_ascii_flow_no_matching_flows() {
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![SyncFlow {
                id: 0,
                entry_point: 99, // Not in our entity set
                nodes: vec![99, 100],
                has_reconvergence: false,
            }],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = render_ascii_flow(&[1, 2], &kg, Some(&fa));
        assert_eq!(result, vec!["(no sync flows)"]);
    }

    #[test]
    fn test_render_ascii_flow_empty_entities() {
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = render_ascii_flow(&[], &kg, Some(&fa));
        assert_eq!(result, vec!["(no sync flows)"]);
    }

    #[test]
    fn test_generate_mermaid_no_flow_data() {
        let kg = KnowledgeGraph::empty();
        let result = generate_mermaid(&[1, 2], &kg, None);
        assert_eq!(result, "graph TD\n");
    }

    #[test]
    fn test_generate_mermaid_empty_entities() {
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = generate_mermaid(&[], &kg, Some(&fa));
        assert_eq!(result, "graph TD\n");
    }

    #[test]
    fn test_generate_mermaid_no_matching_flows() {
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![SyncFlow {
                id: 0,
                entry_point: 99,
                nodes: vec![99],
                has_reconvergence: false,
            }],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = generate_mermaid(&[1, 2], &kg, Some(&fa));
        assert_eq!(result, "graph TD\n"); // No matching flows
    }
}
