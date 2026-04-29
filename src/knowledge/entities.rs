use petgraph::graph::NodeIndex;
use serde::{Deserialize, Serialize};

use crate::analyzer::symbols::{RelationKind, Symbol};

pub type EntityId = usize;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entity {
    pub symbol: Symbol,
    #[serde(skip)]
    pub node_index: Option<NodeIndex>,
}

impl Entity {
    pub fn new(symbol: Symbol) -> Self {
        Self {
            symbol,
            node_index: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct Relationship {
    pub from: EntityId,
    pub to: EntityId,
    pub kind: RelationKind,
}
