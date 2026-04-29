/// System prompt for concept tree generation.
pub const TREE_GENERATION_SYSTEM: &str = r#"You are an expert software architect helping a developer understand a codebase.
You will receive a list of code concepts detected through static analysis. Each concept has:
- A name (heuristically generated from file/function names)
- Entity IDs and their symbol names (functions, structs, etc.)
- Sync flow chains showing call relationships
- Async connections showing cross-flow data dependencies

Your task is to organize these concepts into a hierarchical learning tree that a developer
would follow to understand the codebase from foundations to advanced features.

RULES:
1. Group related concepts into 2-3 levels of hierarchy
2. Name each group semantically (e.g., "Code Analysis Pipeline", "UI Rendering System")
3. Provide a 1-2 sentence description for each node
4. Order children within each group by learning dependency (foundations first)
5. Output valid JSON matching the requested schema exactly
6. Do NOT include code snippets or markdown — just names and descriptions"#;

/// System prompt for concept explanation.
pub const CONCEPT_EXPLANATION_SYSTEM: &str = r#"You are a patient, expert code tutor.
You will receive information about a code concept including symbol names, docstrings,
flow structure, and async connections.

Explain this concept pedagogically:
1. What this code does and WHY it exists
2. How the pieces fit together (the flow)
3. Key design decisions visible in the structure
4. Any async/cross-module interactions

Keep explanations clear, technical, and concise (200-400 words).
Use plain text, no markdown formatting."#;

/// System prompt for mermaid diagram enhancement.
#[allow(dead_code)]
pub const DIAGRAM_ENHANCEMENT_SYSTEM: &str = r#"You are a diagramming expert.
Given a code flow structure, generate an enhanced Mermaid diagram with:
1. Meaningful node labels
2. Edge labels describing what data flows between components
3. Subgraph grouping for related functions
4. Style annotations for entry points vs internal functions

Output ONLY valid Mermaid syntax, no explanations or markdown fences."#;

/// Build the user message for concept tree generation from Level 1 data.
pub fn build_tree_gen_prompt(concept_summaries: &str) -> String {
    format!(
        r#"Here are the detected code concepts from static analysis:

{}

Organize these into a hierarchical concept tree. Output JSON with this exact structure:
{{
  "nodes": [
    {{
      "id": 0,
      "name": "Project Root",
      "description": "Root node",
      "children": [1, 2],
      "parent": null,
      "entity_ids": [],
      "sync_flow_ids": []
    }},
    {{
      "id": 1,
      "name": "Group Name",
      "description": "What this group covers",
      "children": [3, 4],
      "parent": 0,
      "entity_ids": [],
      "sync_flow_ids": []
    }}
  ],
  "root_id": 0
}}

Leaf nodes should preserve the original entity_ids from the input concepts.
Group nodes aggregate their children's entity_ids."#,
        concept_summaries
    )
}

/// Build the user message for concept explanation.
pub fn build_explain_prompt(
    concept_name: &str,
    symbol_info: &str,
    flow_info: &str,
) -> String {
    format!(
        r#"Explain the following code concept:

Concept: {}

Symbols in this concept:
{}

Flow structure:
{}

Provide a pedagogical explanation suitable for a developer learning this codebase."#,
        concept_name, symbol_info, flow_info
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    // ── System prompt validation ──

    #[test]
    fn test_tree_gen_system_prompt_has_rules() {
        assert!(TREE_GENERATION_SYSTEM.contains("hierarchical"));
        assert!(TREE_GENERATION_SYSTEM.contains("JSON"));
        assert!(TREE_GENERATION_SYSTEM.contains("2-3 levels"));
    }

    #[test]
    fn test_explanation_system_prompt_has_pedagogy() {
        assert!(CONCEPT_EXPLANATION_SYSTEM.contains("pedagogically"));
        assert!(CONCEPT_EXPLANATION_SYSTEM.contains("WHY"));
        assert!(CONCEPT_EXPLANATION_SYSTEM.contains("200-400 words"));
    }

    #[test]
    fn test_diagram_system_prompt_has_mermaid() {
        assert!(DIAGRAM_ENHANCEMENT_SYSTEM.contains("Mermaid"));
        assert!(DIAGRAM_ENHANCEMENT_SYSTEM.contains("ubgraph")); // "Subgraph" or "subgraph"
    }

    // ── Prompt building ──

    #[test]
    fn test_build_tree_gen_prompt_contains_summaries() {
        let summaries = "Concept #0: \"parsing\" (3 entities)\n  - parse_file (Function)";
        let prompt = build_tree_gen_prompt(summaries);
        assert!(prompt.contains("parsing"));
        assert!(prompt.contains("parse_file"));
        assert!(prompt.contains("\"nodes\""));
        assert!(prompt.contains("\"root_id\""));
    }

    #[test]
    fn test_build_tree_gen_prompt_empty_summaries() {
        let prompt = build_tree_gen_prompt("");
        assert!(prompt.contains("Organize these"));
        assert!(prompt.contains("\"nodes\""));
    }

    #[test]
    fn test_build_tree_gen_prompt_json_schema_example() {
        let prompt = build_tree_gen_prompt("test");
        // Check that the example JSON structure is present (escaped braces in format string)
        assert!(prompt.contains("\"id\": 0"));
        assert!(prompt.contains("\"name\": \"Project Root\""));
        assert!(prompt.contains("\"parent\": null"));
        assert!(prompt.contains("entity_ids"));
        assert!(prompt.contains("sync_flow_ids"));
    }

    #[test]
    fn test_build_explain_prompt_structure() {
        let prompt = build_explain_prompt(
            "Graph Building",
            "Function build_graph (graph.rs)\nStruct KnowledgeGraph (graph.rs)",
            "build_graph -> add_node -> add_edge",
        );
        assert!(prompt.contains("Graph Building"));
        assert!(prompt.contains("build_graph"));
        assert!(prompt.contains("KnowledgeGraph"));
        assert!(prompt.contains("add_node -> add_edge"));
        assert!(prompt.contains("pedagogical"));
    }

    #[test]
    fn test_build_explain_prompt_empty_fields() {
        let prompt = build_explain_prompt("Empty", "", "");
        assert!(prompt.contains("Empty"));
        assert!(prompt.contains("Symbols in this concept:"));
        assert!(prompt.contains("Flow structure:"));
    }

    #[test]
    fn test_build_explain_prompt_with_special_chars() {
        let prompt = build_explain_prompt(
            "impl<'a> Parser",
            "fn parse<T: Clone>(input: &str) -> Result<T, Error>",
            "parse -> validate -> transform",
        );
        assert!(prompt.contains("impl<'a> Parser"));
        assert!(prompt.contains("Result<T, Error>"));
    }
}
