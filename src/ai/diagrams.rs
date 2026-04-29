use std::collections::HashMap;
use std::path::Path;

use anyhow::Result;

use crate::knowledge::concept_tree::ConceptNode;
use crate::knowledge::graph::KnowledgeGraph;
use crate::ui::widgets::flow_diagram;

use super::client::{LlmClient, Message};
use super::prompts;

/// Cache for AI-generated mermaid diagrams.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct DiagramCache {
    pub diagrams: HashMap<String, String>,
}

impl DiagramCache {
    pub fn load(project_path: &Path) -> Self {
        let path = project_path
            .join(".codenav")
            .join("ai_cache")
            .join("diagrams.json");
        match std::fs::read_to_string(path) {
            Ok(content) => serde_json::from_str(&content).unwrap_or_default(),
            Err(_) => Self::default(),
        }
    }

    pub fn save(&self, project_path: &Path) -> Result<()> {
        let dir = project_path.join(".codenav").join("ai_cache");
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(dir.join("diagrams.json"), json)?;
        Ok(())
    }

    pub fn get(&self, concept_name: &str) -> Option<&String> {
        self.diagrams.get(concept_name)
    }

    pub fn insert(&mut self, concept_name: String, diagram: String) {
        self.diagrams.insert(concept_name, diagram);
    }
}

/// Generate a deterministic mermaid diagram (no AI needed).
pub fn generate_mermaid_deterministic(
    node: &ConceptNode,
    kg: &KnowledgeGraph,
    flow_analysis: Option<&crate::knowledge::flows::FlowAnalysis>,
) -> String {
    flow_diagram::generate_mermaid(&node.entity_ids, kg, flow_analysis)
}

/// Generate an enhanced mermaid diagram using AI.
#[allow(dead_code)]
pub async fn generate_mermaid_ai(
    client: &dyn LlmClient,
    node: &ConceptNode,
    kg: &KnowledgeGraph,
    flow_analysis: Option<&crate::knowledge::flows::FlowAnalysis>,
) -> Result<String> {
    // Start with deterministic diagram as base
    let base_mermaid = generate_mermaid_deterministic(node, kg, flow_analysis);

    // Build symbol context
    let symbol_info: Vec<String> = node
        .entity_ids
        .iter()
        .filter_map(|&id| kg.entity_by_id(id))
        .map(|e| format!("{}: {} ({})", e.symbol.name, e.symbol.kind,
            e.symbol.file_path.file_name()
                .map(|f| f.to_string_lossy().to_string())
                .unwrap_or_default()))
        .take(20)
        .collect();

    let user_msg = format!(
        "Here is a basic Mermaid diagram of the \"{}\" concept:\n\n{}\n\nSymbols:\n{}\n\nEnhance this diagram with better labels, subgraph grouping, and edge annotations. Output only valid Mermaid syntax.",
        node.name,
        base_mermaid,
        symbol_info.join("\n")
    );

    let messages = vec![Message {
        role: "user".to_string(),
        content: user_msg,
    }];

    let response = client
        .complete(messages, prompts::DIAGRAM_ENHANCEMENT_SYSTEM, 2048)
        .await?;

    // Strip markdown fences if present
    let mermaid = response
        .trim()
        .strip_prefix("```mermaid")
        .or_else(|| response.trim().strip_prefix("```"))
        .unwrap_or(response.trim());
    let mermaid = mermaid.strip_suffix("```").unwrap_or(mermaid);

    Ok(mermaid.trim().to_string())
}

/// Open a mermaid diagram externally (render to SVG/PNG or open in browser).
pub fn open_mermaid_external(mermaid_source: &str, concept_name: &str) -> Result<()> {
    // Write to temp file
    let temp_dir = std::env::temp_dir();
    let safe_name: String = concept_name
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '_' })
        .collect();
    let mmd_path = temp_dir.join(format!("codenav_{}.mmd", safe_name));
    std::fs::write(&mmd_path, mermaid_source)?;

    // Try mmdc (mermaid-cli) first
    if let Ok(output) = std::process::Command::new("mmdc")
        .arg("-i")
        .arg(&mmd_path)
        .arg("-o")
        .arg(temp_dir.join(format!("codenav_{}.svg", safe_name)))
        .output()
    {
        if output.status.success() {
            let svg_path = temp_dir.join(format!("codenav_{}.svg", safe_name));
            let _ = std::process::Command::new("xdg-open")
                .arg(&svg_path)
                .spawn();
            return Ok(());
        }
    }

    // Fallback: write HTML with mermaid.js CDN and open in browser
    let html_content = format!(
        r#"<!DOCTYPE html>
<html><head>
<script src="https://cdn.jsdelivr.net/npm/mermaid/dist/mermaid.min.js"></script>
<style>body {{ background: #1e1e2e; display: flex; justify-content: center; padding: 2em; }}</style>
</head><body>
<pre class="mermaid">
{}
</pre>
<script>mermaid.initialize({{ startOnLoad: true, theme: 'dark' }});</script>
</body></html>"#,
        mermaid_source
    );

    let html_path = temp_dir.join(format!("codenav_{}.html", safe_name));
    std::fs::write(&html_path, html_content)?;

    let _ = std::process::Command::new("xdg-open")
        .arg(&html_path)
        .spawn();

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::knowledge::concept_tree::ConceptNode;
    use crate::knowledge::flows::FlowAnalysis;

    fn make_node(name: &str, entity_ids: Vec<usize>) -> ConceptNode {
        ConceptNode {
            id: 0,
            name: name.to_string(),
            description: "test".to_string(),
            children: vec![],
            parent: None,
            entity_ids,
            sync_flow_ids: vec![],
            explanation: None,
            mermaid_source: None,
            is_dynamic: false,
        }
    }

    // ── DiagramCache unit tests ──

    #[test]
    fn test_diagram_cache_default_empty() {
        let cache = DiagramCache::default();
        assert!(cache.diagrams.is_empty());
        assert!(cache.get("anything").is_none());
    }

    #[test]
    fn test_diagram_cache_insert_get() {
        let mut cache = DiagramCache::default();
        cache.insert("Parsing".to_string(), "graph TD\n    A-->B".to_string());
        assert_eq!(cache.get("Parsing"), Some(&"graph TD\n    A-->B".to_string()));
    }

    #[test]
    fn test_diagram_cache_overwrite() {
        let mut cache = DiagramCache::default();
        cache.insert("X".to_string(), "v1".to_string());
        cache.insert("X".to_string(), "v2".to_string());
        assert_eq!(cache.get("X"), Some(&"v2".to_string()));
        assert_eq!(cache.diagrams.len(), 1);
    }

    #[test]
    fn test_diagram_cache_serialization_roundtrip() {
        let mut cache = DiagramCache::default();
        cache.insert("A".to_string(), "graph TD\n    A-->B".to_string());
        cache.insert("B".to_string(), "graph LR\n    X-->Y".to_string());

        let json = serde_json::to_string(&cache).unwrap();
        let deserialized: DiagramCache = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.diagrams.len(), 2);
        assert_eq!(deserialized.get("A"), Some(&"graph TD\n    A-->B".to_string()));
    }

    #[test]
    fn test_diagram_cache_save_load_roundtrip() {
        let mut cache = DiagramCache::default();
        cache.insert("Flow".to_string(), "graph TD\n    start-->end".to_string());

        let tmp = std::env::temp_dir().join("codenav_test_diagram_cache");
        let _ = std::fs::create_dir_all(&tmp);

        cache.save(&tmp).unwrap();
        let loaded = DiagramCache::load(&tmp);
        assert_eq!(loaded.diagrams.len(), 1);
        assert_eq!(loaded.get("Flow"), Some(&"graph TD\n    start-->end".to_string()));

        // Cleanup
        let _ = std::fs::remove_dir_all(tmp.join(".codenav"));
    }

    #[test]
    fn test_diagram_cache_load_nonexistent() {
        let cache = DiagramCache::load(std::path::Path::new("/tmp/codenav_nonexistent_diag_xyz"));
        assert!(cache.diagrams.is_empty());
    }

    #[test]
    fn test_diagram_cache_load_corrupted() {
        let tmp = std::env::temp_dir().join("codenav_test_diag_corrupt");
        let dir = tmp.join(".codenav").join("ai_cache");
        let _ = std::fs::create_dir_all(&dir);
        std::fs::write(dir.join("diagrams.json"), "{broken").unwrap();

        let cache = DiagramCache::load(&tmp);
        assert!(cache.diagrams.is_empty());

        let _ = std::fs::remove_dir_all(tmp.join(".codenav"));
    }

    // ── Deterministic mermaid generation ──

    #[test]
    fn test_deterministic_mermaid_empty_node() {
        let node = make_node("Empty", vec![]);
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = generate_mermaid_deterministic(&node, &kg, Some(&fa));
        assert_eq!(result, "graph TD\n"); // No nodes to add
    }

    #[test]
    fn test_deterministic_mermaid_no_flow_analysis() {
        let node = make_node("Test", vec![1, 2, 3]);
        let kg = KnowledgeGraph::empty();
        let result = generate_mermaid_deterministic(&node, &kg, None);
        assert_eq!(result, "graph TD\n"); // No flow data
    }

    #[test]
    fn test_deterministic_mermaid_no_matching_entities() {
        let node = make_node("Test", vec![99, 100]); // IDs not in KG
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = generate_mermaid_deterministic(&node, &kg, Some(&fa));
        assert_eq!(result, "graph TD\n");
    }

    // ── open_mermaid_external file writing ──

    #[test]
    fn test_open_mermaid_external_writes_files() {
        let mermaid = "graph TD\n    A-->B";
        let concept_name = "Test Concept";

        // This will write the .mmd file and attempt to run mmdc/xdg-open
        // The mmdc/xdg-open might fail (not installed), but the file should be written
        let _ = open_mermaid_external(mermaid, concept_name);

        let temp_dir = std::env::temp_dir();
        let mmd_path = temp_dir.join("codenav_Test_Concept.mmd");
        assert!(mmd_path.exists());
        let content = std::fs::read_to_string(&mmd_path).unwrap();
        assert_eq!(content, mermaid);

        // HTML fallback should also exist (mmdc likely not installed in test)
        let html_path = temp_dir.join("codenav_Test_Concept.html");
        if html_path.exists() {
            let html = std::fs::read_to_string(&html_path).unwrap();
            assert!(html.contains("mermaid"));
            assert!(html.contains("A-->B"));
        }

        // Cleanup
        let _ = std::fs::remove_file(mmd_path);
        let _ = std::fs::remove_file(html_path);
    }

    #[test]
    fn test_open_mermaid_external_sanitizes_name() {
        let mermaid = "graph TD\n    X-->Y";
        let concept_name = "My/Special Name!";
        let _ = open_mermaid_external(mermaid, concept_name);

        let temp_dir = std::env::temp_dir();
        // Special chars replaced with _
        let mmd_path = temp_dir.join("codenav_My_Special_Name_.mmd");
        assert!(mmd_path.exists());

        let _ = std::fs::remove_file(&mmd_path);
        let _ = std::fs::remove_file(temp_dir.join("codenav_My_Special_Name_.html"));
    }
}
