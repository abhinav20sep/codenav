use anyhow::Result;

use crate::knowledge::concept_tree::ConceptTree;
use crate::knowledge::concepts::Concept;
use crate::knowledge::flows::FlowAnalysis;
use crate::knowledge::graph::KnowledgeGraph;

use super::client::LlmClient;
use super::prompts;
use super::client::Message;

/// Generate a concept tree using Claude AI.
/// Falls back to heuristic tree if AI fails.
pub async fn generate_concept_tree(
    client: &dyn LlmClient,
    concepts: &[Concept],
    kg: &KnowledgeGraph,
    fa: &FlowAnalysis,
) -> Result<ConceptTree> {
    // Build summary of Level 1 concepts for the prompt
    let concept_summaries = build_concept_summaries(concepts, kg, fa);

    let user_msg = prompts::build_tree_gen_prompt(&concept_summaries);

    let messages = vec![Message {
        role: "user".to_string(),
        content: user_msg,
    }];

    tracing::info!("Requesting AI concept tree generation (model: {})", client.model());

    let response = client
        .complete(messages, prompts::TREE_GENERATION_SYSTEM, 4096)
        .await?;

    // Try to extract JSON from the response
    let json_str = extract_json(&response)?;

    // Parse into ConceptTree
    let tree: ConceptTree = serde_json::from_str(&json_str)
        .map_err(|e| anyhow::anyhow!("Failed to parse AI response as ConceptTree: {}", e))?;

    // Validate the tree
    if tree.nodes.is_empty() {
        anyhow::bail!("AI returned an empty concept tree");
    }

    tracing::info!(
        "AI generated concept tree with {} nodes",
        tree.nodes.len()
    );

    Ok(tree)
}

/// Build a text summary of all concepts for the AI prompt.
fn build_concept_summaries(
    concepts: &[Concept],
    kg: &KnowledgeGraph,
    fa: &FlowAnalysis,
) -> String {
    let mut summaries = Vec::new();

    for concept in concepts {
        let mut lines = Vec::new();
        lines.push(format!(
            "Concept #{}: \"{}\" ({} entities)",
            concept.id,
            concept.name,
            concept.entity_ids.len()
        ));

        // List symbol names and kinds
        let symbols: Vec<String> = concept
            .entity_ids
            .iter()
            .filter_map(|&id| kg.entity_by_id(id))
            .map(|e| format!("  - {} ({})", e.symbol.name, e.symbol.kind))
            .take(20) // Limit to avoid massive prompts
            .collect();
        lines.extend(symbols);

        // List file paths
        let files: Vec<String> = concept
            .file_paths
            .iter()
            .map(|p| {
                format!(
                    "  file: {}",
                    p.file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_default()
                )
            })
            .collect();
        lines.extend(files);

        // Find relevant sync flows
        let entity_set: std::collections::HashSet<usize> =
            concept.entity_ids.iter().copied().collect();
        for flow in &fa.sync_flows {
            if entity_set.contains(&flow.entry_point) {
                let chain: Vec<String> = flow
                    .nodes
                    .iter()
                    .filter(|id| entity_set.contains(id))
                    .filter_map(|&id| kg.entity_by_id(id).map(|e| e.symbol.name.clone()))
                    .collect();
                if !chain.is_empty() {
                    lines.push(format!("  flow: {}", chain.join(" -> ")));
                }
            }
        }

        summaries.push(lines.join("\n"));
    }

    summaries.join("\n\n")
}

/// Extract JSON from AI response (handles markdown fences, preamble text, etc.)
fn extract_json(response: &str) -> Result<String> {
    // Try direct parse first
    if serde_json::from_str::<serde_json::Value>(response.trim()).is_ok() {
        return Ok(response.trim().to_string());
    }

    // Try extracting from ```json ... ``` fences
    if let Some(start) = response.find("```json") {
        let after_fence = &response[start + 7..];
        if let Some(end) = after_fence.find("```") {
            let json = after_fence[..end].trim();
            if serde_json::from_str::<serde_json::Value>(json).is_ok() {
                return Ok(json.to_string());
            }
        }
    }

    // Try extracting from ``` ... ``` fences
    if let Some(start) = response.find("```") {
        let after_fence = &response[start + 3..];
        // Skip optional language tag on same line
        let after_tag = if let Some(nl) = after_fence.find('\n') {
            &after_fence[nl + 1..]
        } else {
            after_fence
        };
        if let Some(end) = after_tag.find("```") {
            let json = after_tag[..end].trim();
            if serde_json::from_str::<serde_json::Value>(json).is_ok() {
                return Ok(json.to_string());
            }
        }
    }

    // Try finding first { ... } block
    if let Some(start) = response.find('{') {
        if let Some(end) = response.rfind('}') {
            let json = &response[start..=end];
            if serde_json::from_str::<serde_json::Value>(json).is_ok() {
                return Ok(json.to_string());
            }
        }
    }

    anyhow::bail!("Could not extract valid JSON from AI response")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_json_direct() {
        let json = r#"{"nodes": [], "root_id": 0}"#;
        let result = extract_json(json).unwrap();
        assert_eq!(result, json);
    }

    #[test]
    fn test_extract_json_with_whitespace() {
        let json = "  \n{\"nodes\": [], \"root_id\": 0}\n  ";
        let result = extract_json(json).unwrap();
        assert_eq!(result, "{\"nodes\": [], \"root_id\": 0}");
    }

    #[test]
    fn test_extract_json_from_json_fence() {
        let response = "Here is the tree:\n```json\n{\"nodes\": [], \"root_id\": 0}\n```\nDone.";
        let result = extract_json(response).unwrap();
        assert_eq!(result, "{\"nodes\": [], \"root_id\": 0}");
    }

    #[test]
    fn test_extract_json_from_plain_fence() {
        let response = "Result:\n```\n{\"nodes\": [], \"root_id\": 0}\n```";
        let result = extract_json(response).unwrap();
        assert_eq!(result, "{\"nodes\": [], \"root_id\": 0}");
    }

    #[test]
    fn test_extract_json_from_fence_with_lang_tag() {
        let response = "```javascript\n{\"nodes\": [], \"root_id\": 0}\n```";
        let result = extract_json(response).unwrap();
        assert_eq!(result, "{\"nodes\": [], \"root_id\": 0}");
    }

    #[test]
    fn test_extract_json_from_preamble() {
        let response = "I've organized the concepts. Here is the tree: {\"nodes\": [], \"root_id\": 0} — that covers everything.";
        let result = extract_json(response).unwrap();
        assert_eq!(result, "{\"nodes\": [], \"root_id\": 0}");
    }

    #[test]
    fn test_extract_json_nested_braces() {
        let response = r#"Ok: {"nodes": [{"id": 0, "name": "Root"}], "root_id": 0}"#;
        let result = extract_json(response).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(parsed["root_id"], 0);
        assert_eq!(parsed["nodes"][0]["name"], "Root");
    }

    #[test]
    fn test_extract_json_invalid() {
        let response = "No JSON here at all, just plain text.";
        assert!(extract_json(response).is_err());
    }

    #[test]
    fn test_extract_json_malformed() {
        let response = "Here: {not valid json}";
        assert!(extract_json(response).is_err());
    }

    #[test]
    fn test_extract_json_empty_response() {
        assert!(extract_json("").is_err());
    }

    #[test]
    fn test_extract_json_fence_with_invalid_json() {
        let response = "```json\n{invalid}\n```";
        // Should still fall through to braces extraction, which also fails
        assert!(extract_json(response).is_err());
    }

    #[test]
    fn test_build_concept_summaries_empty() {
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![],
            async_connections: vec![],
            async_flows: vec![],
        };
        let result = build_concept_summaries(&[], &kg, &fa);
        assert!(result.is_empty());
    }

    #[test]
    fn test_build_concept_summaries_basic() {
        let kg = KnowledgeGraph::empty();
        let fa = FlowAnalysis {
            sync_flows: vec![],
            async_connections: vec![],
            async_flows: vec![],
        };
        let concepts = vec![Concept {
            id: 0,
            name: "test_concept".into(),
            entity_ids: vec![0, 1],
            file_paths: vec![std::path::PathBuf::from("src/test.rs")],
        }];
        let result = build_concept_summaries(&concepts, &kg, &fa);
        assert!(result.contains("test_concept"));
        assert!(result.contains("2 entities"));
        assert!(result.contains("test.rs"));
    }
}
