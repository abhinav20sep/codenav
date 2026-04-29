use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;

use crate::knowledge::concept_tree::ConceptNode;
use crate::knowledge::graph::KnowledgeGraph;

use super::client::{LlmClient, Message};
use super::prompts;

/// Cache for AI-generated concept explanations.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct ExplanationCache {
    /// Keyed by concept node name (not ID, since IDs can change).
    pub explanations: HashMap<String, String>,
}

impl ExplanationCache {
    pub fn load(project_path: &Path) -> Self {
        let path = project_path
            .join(".codenav")
            .join("ai_cache")
            .join("explanations.json");
        match std::fs::read_to_string(path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, project_path: &Path) -> Result<()> {
        let dir = project_path.join(".codenav").join("ai_cache");
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(dir.join("explanations.json"), json)?;
        Ok(())
    }

    pub fn get(&self, concept_name: &str) -> Option<&String> {
        self.explanations.get(concept_name)
    }

    pub fn insert(&mut self, concept_name: String, explanation: String) {
        self.explanations.insert(concept_name, explanation);
    }
}

/// Generate an explanation for a concept node using Claude AI.
#[allow(dead_code)]
pub async fn explain_concept(
    client: &dyn LlmClient,
    node: &ConceptNode,
    kg: &KnowledgeGraph,
) -> Result<String> {
    // Build symbol info
    let symbol_info: Vec<String> = node
        .entity_ids
        .iter()
        .filter_map(|&id| kg.entity_by_id(id))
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
        .take(30) // Limit to avoid exceeding context
        .collect();

    // Build flow info
    let flow_info = if node.sync_flow_ids.is_empty() {
        "No sync flow data available.".to_string()
    } else {
        format!("Sync flow IDs: {:?}", node.sync_flow_ids)
    };

    let user_msg = prompts::build_explain_prompt(
        &node.name,
        &symbol_info.join("\n"),
        &flow_info,
    );

    let messages = vec![Message {
        role: "user".to_string(),
        content: user_msg,
    }];

    let response = client
        .complete(messages, prompts::CONCEPT_EXPLANATION_SYSTEM, 1024)
        .await?;

    Ok(response)
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── ExplanationCache unit tests ──

    #[test]
    fn test_cache_default_is_empty() {
        let cache = ExplanationCache::default();
        assert!(cache.explanations.is_empty());
        assert!(cache.get("anything").is_none());
    }

    #[test]
    fn test_cache_insert_and_get() {
        let mut cache = ExplanationCache::default();
        cache.insert("Parsing".to_string(), "This handles AST parsing.".to_string());
        assert_eq!(cache.get("Parsing"), Some(&"This handles AST parsing.".to_string()));
        assert!(cache.get("Nonexistent").is_none());
    }

    #[test]
    fn test_cache_overwrite() {
        let mut cache = ExplanationCache::default();
        cache.insert("Topic".to_string(), "First version.".to_string());
        cache.insert("Topic".to_string(), "Updated version.".to_string());
        assert_eq!(cache.get("Topic"), Some(&"Updated version.".to_string()));
        assert_eq!(cache.explanations.len(), 1);
    }

    #[test]
    fn test_cache_multiple_entries() {
        let mut cache = ExplanationCache::default();
        cache.insert("A".to_string(), "Explanation A".to_string());
        cache.insert("B".to_string(), "Explanation B".to_string());
        cache.insert("C".to_string(), "Explanation C".to_string());
        assert_eq!(cache.explanations.len(), 3);
        assert_eq!(cache.get("B"), Some(&"Explanation B".to_string()));
    }

    #[test]
    fn test_cache_serialization_roundtrip() {
        let mut cache = ExplanationCache::default();
        cache.insert("Parsing".to_string(), "Handles AST parsing.".to_string());
        cache.insert("Rendering".to_string(), "UI rendering system.".to_string());

        let json = serde_json::to_string(&cache).unwrap();
        let deserialized: ExplanationCache = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.explanations.len(), 2);
        assert_eq!(deserialized.get("Parsing"), Some(&"Handles AST parsing.".to_string()));
        assert_eq!(deserialized.get("Rendering"), Some(&"UI rendering system.".to_string()));
    }

    #[test]
    fn test_cache_save_and_load_roundtrip() {
        let mut cache = ExplanationCache::default();
        cache.insert("GraphBuilding".to_string(), "Builds the knowledge graph from symbols.".to_string());
        cache.insert("FlowAnalysis".to_string(), "Extracts sync and async flows.".to_string());

        let tmp = std::env::temp_dir().join("codenav_test_explain_cache");
        let _ = std::fs::create_dir_all(&tmp);

        cache.save(&tmp).unwrap();
        let loaded = ExplanationCache::load(&tmp);
        assert_eq!(loaded.explanations.len(), 2);
        assert_eq!(loaded.get("GraphBuilding"), Some(&"Builds the knowledge graph from symbols.".to_string()));
        assert_eq!(loaded.get("FlowAnalysis"), Some(&"Extracts sync and async flows.".to_string()));

        // Cleanup
        let _ = std::fs::remove_dir_all(tmp.join(".codenav"));
    }

    #[test]
    fn test_cache_load_nonexistent_returns_default() {
        let cache = ExplanationCache::load(std::path::Path::new("/tmp/codenav_nonexistent_xyz"));
        assert!(cache.explanations.is_empty());
    }

    #[test]
    fn test_cache_load_corrupted_json_returns_default() {
        let tmp = std::env::temp_dir().join("codenav_test_explain_corrupt");
        let dir = tmp.join(".codenav").join("ai_cache");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("explanations.json"), "not valid json").unwrap();

        let cache = ExplanationCache::load(&tmp);
        assert!(cache.explanations.is_empty());

        // Cleanup
        let _ = std::fs::remove_dir_all(tmp.join(".codenav"));
    }
}
