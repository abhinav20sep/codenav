use anyhow::Result;
use std::path::Path;
use tree_sitter::Parser;

use super::symbols::{FieldAccess, RelationKind, Symbol, SymbolKind, SymbolRelation};

/// Parse a single Rust file and extract symbols from its AST.
pub fn parse_file(path: &Path, id_offset: usize) -> Result<Vec<Symbol>> {
    let source = std::fs::read_to_string(path)?;
    let mut parser = Parser::new();
    let language: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    parser.set_language(&language)?;

    let tree = parser
        .parse(&source, None)
        .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", path.display()))?;

    let mut symbols = Vec::new();
    let mut cursor = tree.walk();
    collect_symbols(
        &mut cursor,
        &source,
        path,
        &mut symbols,
        id_offset,
    );

    Ok(symbols)
}

fn collect_symbols(
    cursor: &mut tree_sitter::TreeCursor,
    source: &str,
    file_path: &Path,
    symbols: &mut Vec<Symbol>,
    id_offset: usize,
) {
    loop {
        let node = cursor.node();
        let kind = match node.kind() {
            "function_item" => Some(SymbolKind::Function),
            "struct_item" => Some(SymbolKind::Struct),
            "enum_item" => Some(SymbolKind::Enum),
            "trait_item" => Some(SymbolKind::Trait),
            "impl_item" => Some(SymbolKind::Impl),
            "mod_item" => Some(SymbolKind::Module),
            "const_item" => Some(SymbolKind::Const),
            "type_item" => Some(SymbolKind::TypeAlias),
            "use_declaration" => Some(SymbolKind::Import),
            _ => None,
        };

        if let Some(symbol_kind) = kind {
            let name = extract_name(&node, source, symbol_kind);
            let docstring = extract_docstring(&node, source);
            let id = id_offset + symbols.len();

            symbols.push(Symbol {
                id,
                name,
                kind: symbol_kind,
                file_path: file_path.to_path_buf(),
                line_start: node.start_position().row + 1,
                line_end: node.end_position().row + 1,
                docstring,
            });
        }

        // Recurse into children
        if cursor.goto_first_child() {
            collect_symbols(cursor, source, file_path, symbols, id_offset);
            cursor.goto_parent();
        }

        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn extract_name(node: &tree_sitter::Node, source: &str, kind: SymbolKind) -> String {
    // For impl items, build "impl Type" or "impl Trait for Type"
    if kind == SymbolKind::Impl {
        return extract_impl_name(node, source);
    }

    // For use declarations, take the full text
    if kind == SymbolKind::Import {
        let text = &source[node.byte_range()];
        // Trim "use " prefix and trailing ";"
        return text
            .strip_prefix("use ")
            .unwrap_or(text)
            .trim_end_matches(';')
            .trim()
            .to_string();
    }

    // For everything else, find the "name" child node
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        if child.kind() == "identifier" || child.kind() == "type_identifier" {
            return source[child.byte_range()].to_string();
        }
    }

    "<anonymous>".to_string()
}

fn extract_impl_name(node: &tree_sitter::Node, source: &str) -> String {
    let mut cursor = node.walk();
    let children: Vec<_> = node.children(&mut cursor).collect();

    let mut type_name = None;
    let mut trait_name = None;

    for child in &children {
        match child.kind() {
            "type_identifier" | "generic_type" | "scoped_type_identifier" => {
                let name = source[child.byte_range()].to_string();
                if type_name.is_none() {
                    // First type could be trait or self-type
                    type_name = Some(name);
                } else {
                    // Second type is the self-type when "impl Trait for Type"
                    trait_name = type_name.take();
                    type_name = Some(name);
                }
            }
            _ => {}
        }
    }

    match (trait_name, type_name) {
        (Some(tr), Some(ty)) => format!("impl {} for {}", tr, ty),
        (None, Some(ty)) => format!("impl {}", ty),
        _ => "impl <unknown>".to_string(),
    }
}

fn extract_docstring(node: &tree_sitter::Node, source: &str) -> Option<String> {
    // Look for line_comment or block_comment siblings immediately before this node
    let mut prev = node.prev_sibling();
    let mut doc_lines = Vec::new();

    while let Some(sibling) = prev {
        if sibling.kind() == "line_comment" {
            let text = source[sibling.byte_range()].trim().to_string();
            if text.starts_with("///") || text.starts_with("//!") {
                doc_lines.push(text.trim_start_matches("///").trim_start_matches("//!").trim().to_string());
            } else {
                break;
            }
        } else if sibling.kind() == "attribute_item" {
            // Skip #[...] attributes between doc comments and item
        } else {
            break;
        }
        prev = sibling.prev_sibling();
    }

    if doc_lines.is_empty() {
        None
    } else {
        doc_lines.reverse();
        Some(doc_lines.join("\n"))
    }
}

/// Extract relationships between symbols by analyzing call expressions and nesting.
///
/// Convenience wrapper around `extract_relations_and_field_accesses` that
/// discards field accesses. Prefer the combined function when both are needed.
#[allow(dead_code)]
pub fn extract_relations(symbols: &[Symbol], path: &Path) -> Result<Vec<SymbolRelation>> {
    let (relations, _) = extract_relations_and_field_accesses(symbols, path)?;
    Ok(relations)
}

/// Extract both relationships and field accesses from a single parse pass.
///
/// This avoids re-reading and re-parsing the same file for each extraction.
pub fn extract_relations_and_field_accesses(
    symbols: &[Symbol],
    path: &Path,
) -> Result<(Vec<SymbolRelation>, Vec<FieldAccess>)> {
    let source = std::fs::read_to_string(path)?;
    let mut parser = Parser::new();
    let language: tree_sitter::Language = tree_sitter_rust::LANGUAGE.into();
    parser.set_language(&language)?;

    let tree = parser
        .parse(&source, None)
        .ok_or_else(|| anyhow::anyhow!("Failed to parse {}", path.display()))?;

    let file_symbols: Vec<&Symbol> = symbols
        .iter()
        .filter(|s| s.file_path == path)
        .collect();

    // Extract relations
    let mut relations = Vec::new();
    extract_calls(&tree, &source, &file_symbols, symbols, &mut relations);
    extract_containment(&file_symbols, &mut relations);

    // Extract field accesses
    let mut accesses = Vec::new();
    let mut cursor = tree.walk();
    collect_field_accesses(&mut cursor, &source, &file_symbols, &mut accesses);

    Ok((relations, accesses))
}

fn extract_calls(
    tree: &tree_sitter::Tree,
    source: &str,
    file_symbols: &[&Symbol],
    all_symbols: &[Symbol],
    relations: &mut Vec<SymbolRelation>,
) {
    // Find all call_expression nodes
    let mut cursor = tree.walk();
    let call_sites = find_nodes_of_kind(&mut cursor, "call_expression");

    for call_node_range in &call_sites {
        // Determine which function this call is inside
        let caller = file_symbols
            .iter()
            .filter(|s| s.kind == SymbolKind::Function)
            .find(|s| s.line_start <= call_node_range.0 && call_node_range.1 <= s.line_end);

        let caller = match caller {
            Some(c) => c,
            None => continue,
        };

        // Extract callee name from the call expression source text
        // The callee is typically the first child of call_expression
        let call_text = &source[call_node_range.2..call_node_range.3];
        let callee_name = call_text
            .split('(')
            .next()
            .unwrap_or("")
            .rsplit("::")
            .next()
            .unwrap_or("")
            .trim();

        if callee_name.is_empty() {
            continue;
        }

        // Find matching symbol by name
        if let Some(callee) = all_symbols
            .iter()
            .find(|s| s.kind == SymbolKind::Function && s.name == callee_name && s.id != caller.id)
        {
            relations.push(SymbolRelation {
                from: caller.id,
                to: callee.id,
                kind: RelationKind::Calls,
            });
        }
    }
}

/// Returns Vec<(start_line, end_line, start_byte, end_byte)> for each matching node.
fn find_nodes_of_kind(cursor: &mut tree_sitter::TreeCursor, target_kind: &str) -> Vec<(usize, usize, usize, usize)> {
    let mut results = Vec::new();
    find_nodes_recursive(cursor, target_kind, &mut results);
    results
}

fn find_nodes_recursive(
    cursor: &mut tree_sitter::TreeCursor,
    target_kind: &str,
    results: &mut Vec<(usize, usize, usize, usize)>,
) {
    loop {
        let node = cursor.node();
        if node.kind() == target_kind {
            results.push((
                node.start_position().row + 1,
                node.end_position().row + 1,
                node.start_byte(),
                node.end_byte(),
            ));
        }

        if cursor.goto_first_child() {
            find_nodes_recursive(cursor, target_kind, results);
            cursor.goto_parent();
        }

        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn collect_field_accesses(
    cursor: &mut tree_sitter::TreeCursor,
    source: &str,
    file_symbols: &[&Symbol],
    accesses: &mut Vec<FieldAccess>,
) {
    loop {
        let node = cursor.node();

        if node.kind() == "field_expression" {
            if let Some(access) = try_extract_field_access(&node, source, file_symbols) {
                accesses.push(access);
            }
        }

        // Recurse into children
        if cursor.goto_first_child() {
            collect_field_accesses(cursor, source, file_symbols, accesses);
            cursor.goto_parent();
        }

        if !cursor.goto_next_sibling() {
            break;
        }
    }
}

fn try_extract_field_access(
    node: &tree_sitter::Node,
    source: &str,
    file_symbols: &[&Symbol],
) -> Option<FieldAccess> {
    // Get the field name from the `field` child (field_identifier)
    let field_node = node.child_by_field_name("field")?;
    let field_name = source[field_node.byte_range()].to_string();

    // Skip numeric tuple accesses (.0, .1, etc.)
    if field_name.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }

    // Skip method calls: if the parent is a call_expression and this field_expression
    // is the function being called, it's a method call, not a field access
    if let Some(parent) = node.parent() {
        if parent.kind() == "call_expression" {
            // Check if this field_expression is the function part of the call
            if let Some(func_child) = parent.child_by_field_name("function") {
                if func_child.id() == node.id() {
                    return None;
                }
            }
        }
    }

    // Get the receiver from the `value` child
    let value_node = node.child_by_field_name("value")?;
    let receiver = source[value_node.byte_range()].trim().to_string();

    // Determine if this is a write: check if parent is an assignment and we are the LHS
    let is_write = is_assignment_lhs(node);

    let line = node.start_position().row + 1;

    // Find containing function by line range
    let containing_fn = file_symbols
        .iter()
        .filter(|s| s.kind == SymbolKind::Function)
        .find(|s| s.line_start <= line && line <= s.line_end)?;

    Some(FieldAccess {
        symbol_id: containing_fn.id,
        receiver,
        field_name,
        is_write,
        line,
    })
}

/// Check if a field_expression node is on the left-hand side of an assignment.
fn is_assignment_lhs(node: &tree_sitter::Node) -> bool {
    if let Some(parent) = node.parent() {
        match parent.kind() {
            "assignment_expression" | "compound_assignment_expr" => {
                // Check if this node is the `left` child
                if let Some(left) = parent.child_by_field_name("left") {
                    return left.id() == node.id();
                }
            }
            _ => {}
        }
    }
    false
}

fn extract_containment(file_symbols: &[&Symbol], relations: &mut Vec<SymbolRelation>) {
    // A symbol "contains" another if the child's line range is within the parent's
    // and the parent is a module, impl, or trait
    for parent in file_symbols {
        if !matches!(
            parent.kind,
            SymbolKind::Module | SymbolKind::Impl | SymbolKind::Trait
        ) {
            continue;
        }

        for child in file_symbols {
            if child.id == parent.id {
                continue;
            }
            if child.line_start >= parent.line_start && child.line_end <= parent.line_end {
                relations.push(SymbolRelation {
                    from: parent.id,
                    to: child.id,
                    kind: RelationKind::Contains,
                });
            }
        }
    }
}
