use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use super::concepts::Concept;
use super::entities::EntityId;
use super::flows::FlowId;
use super::graph::KnowledgeGraph;

pub type ConceptNodeId = usize;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConceptNode {
    pub id: ConceptNodeId,
    pub name: String,
    pub description: String,
    pub children: Vec<ConceptNodeId>,
    pub parent: Option<ConceptNodeId>,

    /// Level 1 entity IDs contained in this concept
    pub entity_ids: Vec<EntityId>,
    /// Sync flow IDs associated with this concept
    pub sync_flow_ids: Vec<FlowId>,

    /// AI-generated explanation (populated in Phase 2c)
    pub explanation: Option<String>,
    /// AI-generated mermaid diagram source (populated in Phase 2c)
    pub mermaid_source: Option<String>,

    /// Whether this node was created dynamically by user conversation
    pub is_dynamic: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConceptTree {
    pub nodes: Vec<ConceptNode>,
    pub root_id: ConceptNodeId,
}

impl ConceptTree {
    /// Build a heuristic tree from Level 1 flat concepts (no AI).
    /// Groups concepts by dominant directory path into subtrees.
    pub fn from_flat_concepts(concepts: &[Concept], kg: &KnowledgeGraph) -> Self {
        let mut nodes: Vec<ConceptNode> = Vec::new();

        // Root node = project name (inferred from common path prefix)
        let project_name = infer_project_name(concepts, kg);
        let root_id = 0;
        nodes.push(ConceptNode {
            id: root_id,
            name: project_name,
            description: "Project root".to_string(),
            children: Vec::new(),
            parent: None,
            entity_ids: Vec::new(),
            sync_flow_ids: Vec::new(),
            explanation: None,
            mermaid_source: None,
            is_dynamic: false,
        });

        // Group concepts by primary directory
        let mut dir_groups: HashMap<PathBuf, Vec<usize>> = HashMap::new(); // dir -> concept indices
        for (i, concept) in concepts.iter().enumerate() {
            let dir = primary_directory(concept, kg);
            dir_groups.entry(dir).or_default().push(i);
        }

        // Sort directory groups for stable ordering
        let mut sorted_dirs: Vec<(PathBuf, Vec<usize>)> = dir_groups.into_iter().collect();
        sorted_dirs.sort_by(|a, b| a.0.cmp(&b.0));

        // Create intermediate directory nodes and leaf concept nodes
        for (dir, concept_indices) in sorted_dirs {
            let dir_name = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "root".to_string());

            // If only one concept in this dir, attach directly to root
            if concept_indices.len() == 1 {
                let ci = concept_indices[0];
                let concept = &concepts[ci];
                let leaf_id = nodes.len();
                nodes.push(ConceptNode {
                    id: leaf_id,
                    name: concept.name.clone(),
                    description: format!("{} entities in {}", concept.entity_ids.len(), dir_name),
                    children: Vec::new(),
                    parent: Some(root_id),
                    entity_ids: concept.entity_ids.clone(),
                    sync_flow_ids: Vec::new(),
                    explanation: None,
                    mermaid_source: None,
                    is_dynamic: false,
                });
                nodes[root_id].children.push(leaf_id);
                continue;
            }

            // Create directory group node
            let dir_node_id = nodes.len();
            nodes.push(ConceptNode {
                id: dir_node_id,
                name: dir_name.clone(),
                description: format!("{} concepts in {}/", concept_indices.len(), dir_name),
                children: Vec::new(),
                parent: Some(root_id),
                entity_ids: Vec::new(),
                sync_flow_ids: Vec::new(),
                explanation: None,
                mermaid_source: None,
                is_dynamic: false,
            });
            nodes[root_id].children.push(dir_node_id);

            // Create leaf nodes for each concept in this directory
            for ci in concept_indices {
                let concept = &concepts[ci];
                let leaf_id = nodes.len();
                nodes.push(ConceptNode {
                    id: leaf_id,
                    name: concept.name.clone(),
                    description: format!("{} entities", concept.entity_ids.len()),
                    children: Vec::new(),
                    parent: Some(dir_node_id),
                    entity_ids: concept.entity_ids.clone(),
                    sync_flow_ids: Vec::new(),
                    explanation: None,
                    mermaid_source: None,
                    is_dynamic: false,
                });
                nodes[dir_node_id].children.push(leaf_id);

                // Aggregate entity_ids into the directory node
                nodes[dir_node_id]
                    .entity_ids
                    .extend(concept.entity_ids.iter());
            }
        }

        ConceptTree { nodes, root_id }
    }

    /// Load from .codenav/concept_tree.json
    pub fn load(project_path: &Path) -> Option<Self> {
        let path = project_path.join(".codenav").join("concept_tree.json");
        let content = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&content).ok()
    }

    /// Save to .codenav/concept_tree.json
    pub fn save(&self, project_path: &Path) -> Result<()> {
        let dir = project_path.join(".codenav");
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(dir.join("concept_tree.json"), json)?;
        Ok(())
    }

    pub fn node(&self, id: ConceptNodeId) -> Option<&ConceptNode> {
        self.nodes.get(id)
    }

    #[allow(dead_code)]
    pub fn node_mut(&mut self, id: ConceptNodeId) -> Option<&mut ConceptNode> {
        self.nodes.get_mut(id)
    }

    #[allow(dead_code)]
    pub fn children_of(&self, id: ConceptNodeId) -> Vec<&ConceptNode> {
        match self.nodes.get(id) {
            Some(node) => node
                .children
                .iter()
                .filter_map(|&cid| self.nodes.get(cid))
                .collect(),
            None => Vec::new(),
        }
    }

    #[allow(dead_code)]
    pub fn parent_of(&self, id: ConceptNodeId) -> Option<&ConceptNode> {
        self.nodes
            .get(id)
            .and_then(|n| n.parent)
            .and_then(|pid| self.nodes.get(pid))
    }

    /// DFS pre-order traversal. Returns (node_id, depth) pairs.
    pub fn walk_preorder(&self) -> Vec<(ConceptNodeId, usize)> {
        let mut result = Vec::new();
        self.walk_preorder_recursive(self.root_id, 0, &mut result);
        result
    }

    fn walk_preorder_recursive(
        &self,
        node_id: ConceptNodeId,
        depth: usize,
        result: &mut Vec<(ConceptNodeId, usize)>,
    ) {
        result.push((node_id, depth));
        if let Some(node) = self.nodes.get(node_id) {
            for &child_id in &node.children {
                self.walk_preorder_recursive(child_id, depth + 1, result);
            }
        }
    }

    /// Total number of leaf nodes (concepts with no children).
    pub fn leaf_count(&self) -> usize {
        self.nodes.iter().filter(|n| n.children.is_empty()).count()
    }

    /// Add a dynamic node under the given parent.
    pub fn add_dynamic_node(
        &mut self,
        name: String,
        description: String,
        entity_ids: Vec<EntityId>,
        parent_id: ConceptNodeId,
    ) -> ConceptNodeId {
        let new_id = self.nodes.len();
        self.nodes.push(ConceptNode {
            id: new_id,
            name,
            description,
            children: Vec::new(),
            parent: Some(parent_id),
            entity_ids,
            sync_flow_ids: Vec::new(),
            explanation: None,
            mermaid_source: None,
            is_dynamic: true,
        });
        if let Some(parent) = self.nodes.get_mut(parent_id) {
            parent.children.push(new_id);
        }
        new_id
    }

    /// Merge previously saved dynamic nodes back into the tree.
    /// Tries to find a matching parent by name; falls back to root.
    pub fn merge_dynamic_nodes(&mut self, dynamic: &DynamicNodes) {
        // Build a name→id lookup from the saved dynamic nodes so we can
        // resolve parent references by looking up the original parent's name.
        let saved_name_map: HashMap<ConceptNodeId, String> = dynamic
            .nodes
            .iter()
            .map(|n| (n.id, n.name.clone()))
            .collect();

        for dyn_node in &dynamic.nodes {
            // Try to find the original parent by name in the current tree
            let parent_id = dyn_node
                .parent
                .and_then(|orig_parent_id| {
                    // The original parent might be a saved dynamic node (use saved_name_map)
                    // or a static node. We don't have the static node names from the old tree,
                    // but we can search the current tree for a node with the same name.
                    // This is imperfect but handles the common case.
                    saved_name_map.get(&orig_parent_id)
                        .or_else(|| {
                            // The parent wasn't a dynamic node — search current tree
                            // We don't have the old name, so fall back to root
                            None
                        })
                        .and_then(|parent_name| {
                            self.nodes.iter()
                                .find(|n| n.name == *parent_name && !n.is_dynamic)
                                .map(|n| n.id)
                        })
                })
                .unwrap_or(self.root_id);

            // Skip if a node with the same name already exists (avoid duplicates)
            let already_exists = self.nodes.iter().any(|n| n.name == dyn_node.name && n.is_dynamic);
            if already_exists {
                continue;
            }

            self.add_dynamic_node(
                dyn_node.name.clone(),
                dyn_node.description.clone(),
                dyn_node.entity_ids.clone(),
                parent_id,
            );
        }
    }
}

/// Persisted dynamic nodes — separate from the main tree so they can be
/// merged back after re-indexing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DynamicNodes {
    pub nodes: Vec<ConceptNode>,
}

impl DynamicNodes {
    pub fn load(project_path: &Path) -> Option<Self> {
        let path = project_path.join(".codenav").join("dynamic_nodes.json");
        let content = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&content).ok()
    }

    pub fn save(project_path: &Path, tree: &ConceptTree) -> Result<()> {
        let dynamic: Vec<ConceptNode> = tree
            .nodes
            .iter()
            .filter(|n| n.is_dynamic)
            .cloned()
            .collect();

        if dynamic.is_empty() {
            return Ok(());
        }

        let dir = project_path.join(".codenav");
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(&DynamicNodes { nodes: dynamic })?;
        std::fs::write(dir.join("dynamic_nodes.json"), json)?;
        Ok(())
    }
}

/// Determine the primary directory for a concept based on its entities' file paths.
fn primary_directory(concept: &Concept, _kg: &KnowledgeGraph) -> PathBuf {
    // Count directory occurrences among concept's file paths
    let mut dir_counts: HashMap<PathBuf, usize> = HashMap::new();
    for path in &concept.file_paths {
        if let Some(parent) = path.parent() {
            *dir_counts.entry(parent.to_path_buf()).or_default() += 1;
        }
    }

    dir_counts
        .into_iter()
        .max_by_key(|(_, count)| *count)
        .map(|(dir, _)| dir)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Infer project name from the common prefix of all concept file paths.
fn infer_project_name(concepts: &[Concept], _kg: &KnowledgeGraph) -> String {
    let all_paths: Vec<&PathBuf> = concepts.iter().flat_map(|c| c.file_paths.iter()).collect();

    if all_paths.is_empty() {
        return "project".to_string();
    }

    // Find common prefix
    if let Some(first) = all_paths.first() {
        let components: Vec<_> = first.components().collect();
        let mut common_len = components.len();

        for path in &all_paths[1..] {
            let other_components: Vec<_> = path.components().collect();
            let mut shared = 0;
            for (a, b) in components.iter().zip(other_components.iter()) {
                if a == b {
                    shared += 1;
                } else {
                    break;
                }
            }
            common_len = common_len.min(shared);
        }

        if common_len > 0 {
            if let Some(last) = components.get(common_len - 1) {
                return last.as_os_str().to_string_lossy().to_string();
            }
        }
    }

    "project".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_tree() -> ConceptTree {
        // Root(0) -> A(1), B(2)
        // A(1) -> C(3), D(4)
        // B(2) -> E(5)
        let nodes = vec![
            ConceptNode {
                id: 0, name: "Root".into(), description: "root".into(),
                children: vec![1, 2], parent: None,
                entity_ids: vec![], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            },
            ConceptNode {
                id: 1, name: "A".into(), description: "group a".into(),
                children: vec![3, 4], parent: Some(0),
                entity_ids: vec![], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            },
            ConceptNode {
                id: 2, name: "B".into(), description: "group b".into(),
                children: vec![5], parent: Some(0),
                entity_ids: vec![], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            },
            ConceptNode {
                id: 3, name: "C".into(), description: "leaf c".into(),
                children: vec![], parent: Some(1),
                entity_ids: vec![10, 11], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            },
            ConceptNode {
                id: 4, name: "D".into(), description: "leaf d".into(),
                children: vec![], parent: Some(1),
                entity_ids: vec![12], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            },
            ConceptNode {
                id: 5, name: "E".into(), description: "leaf e".into(),
                children: vec![], parent: Some(2),
                entity_ids: vec![13, 14], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            },
        ];
        ConceptTree { nodes, root_id: 0 }
    }

    #[test]
    fn test_walk_preorder() {
        let tree = make_tree();
        let walk = tree.walk_preorder();
        let ids: Vec<usize> = walk.iter().map(|&(id, _)| id).collect();
        assert_eq!(ids, vec![0, 1, 3, 4, 2, 5]);

        let depths: Vec<usize> = walk.iter().map(|&(_, d)| d).collect();
        assert_eq!(depths, vec![0, 1, 2, 2, 1, 2]);
    }

    #[test]
    fn test_leaf_count() {
        let tree = make_tree();
        assert_eq!(tree.leaf_count(), 3); // C, D, E
    }

    #[test]
    fn test_add_dynamic_node() {
        let mut tree = make_tree();
        assert_eq!(tree.nodes.len(), 6);

        let new_id = tree.add_dynamic_node(
            "Dynamic".into(), "dynamic desc".into(), vec![99], 2,
        );
        assert_eq!(new_id, 6);
        assert_eq!(tree.nodes.len(), 7);
        assert!(tree.nodes[6].is_dynamic);
        assert_eq!(tree.nodes[6].parent, Some(2));
        assert!(tree.nodes[2].children.contains(&6));
    }

    #[test]
    fn test_merge_dynamic_nodes_dedup() {
        let mut tree = make_tree();

        // Add a dynamic node manually
        tree.add_dynamic_node("MyTopic".into(), "desc".into(), vec![], 0);
        assert_eq!(tree.nodes.len(), 7);

        // Try merging a DynamicNodes with the same name — should be skipped
        let dynamic = DynamicNodes {
            nodes: vec![ConceptNode {
                id: 99, name: "MyTopic".into(), description: "other desc".into(),
                children: vec![], parent: Some(0),
                entity_ids: vec![], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: true,
            }],
        };
        tree.merge_dynamic_nodes(&dynamic);
        assert_eq!(tree.nodes.len(), 7); // No duplicate added
    }

    #[test]
    fn test_merge_dynamic_nodes_new() {
        let mut tree = make_tree();

        let dynamic = DynamicNodes {
            nodes: vec![ConceptNode {
                id: 99, name: "NewTopic".into(), description: "new".into(),
                children: vec![], parent: Some(0),
                entity_ids: vec![50], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: true,
            }],
        };
        tree.merge_dynamic_nodes(&dynamic);
        assert_eq!(tree.nodes.len(), 7); // One new node added
        assert_eq!(tree.nodes[6].name, "NewTopic");
        assert!(tree.nodes[6].is_dynamic);
    }

    #[test]
    fn test_node_accessors() {
        let tree = make_tree();
        assert_eq!(tree.node(0).unwrap().name, "Root");
        assert_eq!(tree.node(3).unwrap().name, "C");
        assert!(tree.node(99).is_none());
    }

    #[test]
    fn test_save_load_roundtrip() {
        let tree = make_tree();
        let tmp = std::env::temp_dir().join("codenav_test_tree");
        let _ = std::fs::create_dir_all(&tmp);

        tree.save(&tmp).unwrap();
        let loaded = ConceptTree::load(&tmp).unwrap();

        assert_eq!(loaded.nodes.len(), tree.nodes.len());
        assert_eq!(loaded.root_id, tree.root_id);
        assert_eq!(loaded.nodes[3].name, "C");

        // Cleanup
        let _ = std::fs::remove_dir_all(tmp.join(".codenav"));
    }

    #[test]
    fn test_from_flat_concepts_empty() {
        let kg = KnowledgeGraph::empty();
        let tree = ConceptTree::from_flat_concepts(&[], &kg);
        assert_eq!(tree.nodes.len(), 1); // Just root
        assert_eq!(tree.root_id, 0);
        assert_eq!(tree.nodes[0].name, "project");
        assert!(tree.nodes[0].children.is_empty());
    }

    #[test]
    fn test_from_flat_concepts_single_concept() {
        let kg = KnowledgeGraph::empty();
        let concepts = vec![Concept {
            id: 0,
            name: "my_concept".into(),
            entity_ids: vec![1, 2],
            file_paths: vec![PathBuf::from("src/foo.rs")],
        }];
        let tree = ConceptTree::from_flat_concepts(&concepts, &kg);
        // Root + 1 leaf (single concept in a dir attaches to root directly)
        assert_eq!(tree.nodes.len(), 2);
        assert_eq!(tree.nodes[1].name, "my_concept");
        assert_eq!(tree.nodes[1].parent, Some(0));
        assert_eq!(tree.nodes[1].entity_ids, vec![1, 2]);
        assert!(tree.nodes[0].children.contains(&1));
    }

    #[test]
    fn test_from_flat_concepts_same_directory_grouping() {
        let kg = KnowledgeGraph::empty();
        let concepts = vec![
            Concept {
                id: 0, name: "c1".into(), entity_ids: vec![1],
                file_paths: vec![PathBuf::from("src/analyzer/parse.rs")],
            },
            Concept {
                id: 1, name: "c2".into(), entity_ids: vec![2],
                file_paths: vec![PathBuf::from("src/analyzer/symbols.rs")],
            },
        ];
        let tree = ConceptTree::from_flat_concepts(&concepts, &kg);
        // Root + 1 directory group ("analyzer") + 2 leaves
        assert_eq!(tree.nodes.len(), 4);
        // Root has one child (the directory group)
        assert_eq!(tree.nodes[0].children.len(), 1);
        let dir_id = tree.nodes[0].children[0];
        assert_eq!(tree.nodes[dir_id].name, "analyzer");
        assert_eq!(tree.nodes[dir_id].children.len(), 2);
    }

    #[test]
    fn test_from_flat_concepts_multiple_directories() {
        let kg = KnowledgeGraph::empty();
        let concepts = vec![
            Concept {
                id: 0, name: "c1".into(), entity_ids: vec![1],
                file_paths: vec![PathBuf::from("src/analyzer/parse.rs")],
            },
            Concept {
                id: 1, name: "c2".into(), entity_ids: vec![2],
                file_paths: vec![PathBuf::from("src/analyzer/symbols.rs")],
            },
            Concept {
                id: 2, name: "c3".into(), entity_ids: vec![3],
                file_paths: vec![PathBuf::from("src/ui/render.rs")],
            },
        ];
        let tree = ConceptTree::from_flat_concepts(&concepts, &kg);
        // Root has 2 children: "analyzer" group (2 leaves) + c3 single (attached to root)
        assert_eq!(tree.nodes[0].children.len(), 2);
    }

    #[test]
    fn test_dynamic_nodes_save_load_roundtrip() {
        let mut tree = make_tree();
        tree.add_dynamic_node("Dyn1".into(), "desc1".into(), vec![100], 0);
        tree.add_dynamic_node("Dyn2".into(), "desc2".into(), vec![101], 2);

        let tmp = std::env::temp_dir().join("codenav_test_dynamic");
        let _ = std::fs::create_dir_all(&tmp);

        DynamicNodes::save(&tmp, &tree).unwrap();
        let loaded = DynamicNodes::load(&tmp).unwrap();
        assert_eq!(loaded.nodes.len(), 2);
        assert_eq!(loaded.nodes[0].name, "Dyn1");
        assert_eq!(loaded.nodes[1].name, "Dyn2");
        assert!(loaded.nodes[0].is_dynamic);

        // Cleanup
        let _ = std::fs::remove_dir_all(tmp.join(".codenav"));
    }

    #[test]
    fn test_dynamic_nodes_save_empty_does_nothing() {
        let tree = make_tree(); // No dynamic nodes
        let tmp = std::env::temp_dir().join("codenav_test_dyn_empty");
        let _ = std::fs::create_dir_all(&tmp);
        let _ = std::fs::remove_dir_all(tmp.join(".codenav")); // Ensure clean

        DynamicNodes::save(&tmp, &tree).unwrap();
        // File shouldn't be created
        assert!(DynamicNodes::load(&tmp).is_none());
    }

    #[test]
    fn test_walk_preorder_single_node() {
        let tree = ConceptTree {
            nodes: vec![ConceptNode {
                id: 0, name: "Root".into(), description: "".into(),
                children: vec![], parent: None,
                entity_ids: vec![], sync_flow_ids: vec![],
                explanation: None, mermaid_source: None, is_dynamic: false,
            }],
            root_id: 0,
        };
        let walk = tree.walk_preorder();
        assert_eq!(walk.len(), 1);
        assert_eq!(walk[0], (0, 0));
    }

    #[test]
    fn test_leaf_count_all_leaves() {
        let tree = ConceptTree {
            nodes: vec![
                ConceptNode {
                    id: 0, name: "Root".into(), description: "".into(),
                    children: vec![1, 2, 3], parent: None,
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                ConceptNode {
                    id: 1, name: "A".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                ConceptNode {
                    id: 2, name: "B".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
                ConceptNode {
                    id: 3, name: "C".into(), description: "".into(),
                    children: vec![], parent: Some(0),
                    entity_ids: vec![], sync_flow_ids: vec![],
                    explanation: None, mermaid_source: None, is_dynamic: false,
                },
            ],
            root_id: 0,
        };
        assert_eq!(tree.leaf_count(), 3);
    }

    #[test]
    fn test_add_dynamic_node_to_nonexistent_parent() {
        let mut tree = make_tree();
        let new_id = tree.add_dynamic_node(
            "Orphan".into(), "desc".into(), vec![], 999,
        );
        // Node is created but parent's children list isn't updated (parent doesn't exist)
        assert_eq!(tree.nodes[new_id].parent, Some(999));
        // The parent node 999 doesn't exist, so no crash
    }
}
