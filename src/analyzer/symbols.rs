use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type SymbolId = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SymbolKind {
    Function,
    Struct,
    Enum,
    Trait,
    Impl,
    Module,
    Const,
    TypeAlias,
    Import,
}

impl std::fmt::Display for SymbolKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SymbolKind::Function => write!(f, "fn"),
            SymbolKind::Struct => write!(f, "struct"),
            SymbolKind::Enum => write!(f, "enum"),
            SymbolKind::Trait => write!(f, "trait"),
            SymbolKind::Impl => write!(f, "impl"),
            SymbolKind::Module => write!(f, "mod"),
            SymbolKind::Const => write!(f, "const"),
            SymbolKind::TypeAlias => write!(f, "type"),
            SymbolKind::Import => write!(f, "use"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Symbol {
    pub id: SymbolId,
    pub name: String,
    pub kind: SymbolKind,
    pub file_path: PathBuf,
    pub line_start: usize,
    pub line_end: usize,
    pub docstring: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RelationKind {
    Calls,
    Contains,
    Imports,
    Implements,
    References,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolRelation {
    pub from: SymbolId,
    pub to: SymbolId,
    pub kind: RelationKind,
}

/// A field access (read or write) detected in a function body.
///
/// Kept separate from `SymbolRelation` because the target (the struct field)
/// may not resolve to a known symbol — we store the receiver and field name
/// as strings and resolve later during flow analysis.
///
/// During async connection detection, only `receiver == "self"` accesses with
/// a resolvable impl type are used for cross-flow matching. Other receivers
/// are stored but currently skipped to avoid false positives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldAccess {
    pub symbol_id: SymbolId, // The function performing the access
    pub receiver: String,    // Raw receiver text, e.g. "self", "config", "self.inner"
    pub field_name: String,  // The field being accessed
    pub is_write: bool,      // true = write, false = read
    pub line: usize,
}
