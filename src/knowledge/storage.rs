use anyhow::Result;
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use super::concepts::Concept;
use super::entities::EntityId;
use super::graph::KnowledgeGraph;

/// Progress tracking for concept presentation.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Progress {
    pub concepts_completed: usize,
    pub concepts_total: usize,
    pub entities_visited: usize,
    pub entities_total: usize,
    #[serde(default)]
    pub sync_flows_total: usize,
    #[serde(default)]
    pub async_flows_total: usize,
}

impl Progress {
    pub fn new(concepts_total: usize, entities_total: usize) -> Self {
        Self {
            concepts_completed: 0,
            concepts_total,
            entities_visited: 0,
            entities_total,
            sync_flows_total: 0,
            async_flows_total: 0,
        }
    }
}

/// Persisted visited entity record — stored as (file_path, symbol_name)
/// so it survives re-indexing where SymbolIds change.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct VisitedRecord {
    pub file_path: PathBuf,
    pub symbol_name: String,
}

/// Persisted progress data including visited entities.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PersistedProgress {
    pub progress: Progress,
    #[serde(default)]
    pub visited_entities: Vec<VisitedRecord>,
}

/// Resolve persisted (file_path, symbol_name) pairs back to current EntityIds.
/// Unresolvable entries are silently dropped.
pub fn resolve_visited_entities(
    records: &[VisitedRecord],
    kg: &KnowledgeGraph,
) -> HashSet<EntityId> {
    let mut visited = HashSet::new();
    for record in records {
        for entity in kg.symbols_in_file(&record.file_path) {
            if entity.symbol.name == record.symbol_name {
                visited.insert(entity.symbol.id);
            }
        }
    }
    visited
}

/// Convert current visited EntityIds into persistable records.
pub fn visited_to_records(
    visited: &HashSet<EntityId>,
    kg: &KnowledgeGraph,
) -> Vec<VisitedRecord> {
    let mut records = Vec::new();
    for &id in visited {
        if let Some(entity) = kg.entity_by_id(id) {
            records.push(VisitedRecord {
                file_path: entity.symbol.file_path.clone(),
                symbol_name: entity.symbol.name.clone(),
            });
        }
    }
    records.sort_by(|a, b| (&a.file_path, &a.symbol_name).cmp(&(&b.file_path, &b.symbol_name)));
    records.dedup_by(|a, b| a.file_path == b.file_path && a.symbol_name == b.symbol_name);
    records
}

/// Recompute progress counters from visited entity set.
pub fn recompute_progress(
    visited: &HashSet<EntityId>,
    concepts: &[Concept],
    entities_total: usize,
) -> (usize, usize) {
    let concepts_completed = concepts
        .iter()
        .filter(|c| !c.entity_ids.is_empty() && c.entity_ids.iter().all(|id| visited.contains(id)))
        .count();
    (concepts_completed, visited.len().min(entities_total))
}

/// Ensure .codenav directory exists and save concept manifest + progress.
pub fn save_state(
    project_path: &Path,
    concepts: &[Concept],
    progress: &Progress,
) -> Result<()> {
    let dir = project_path.join(".codenav");
    std::fs::create_dir_all(&dir)?;
    std::fs::create_dir_all(dir.join("concepts"))?;

    // Save concept manifest
    let manifest = serde_json::to_string_pretty(concepts)?;
    std::fs::write(dir.join("concepts").join("manifest.json"), manifest)?;

    // Save progress
    let progress_json = serde_json::to_string_pretty(progress)?;
    std::fs::write(dir.join("progress.json"), progress_json)?;

    Ok(())
}

/// Save full progress with visited entities.
pub fn save_full_progress(
    project_path: &Path,
    progress: &Progress,
    visited: &HashSet<EntityId>,
    kg: &KnowledgeGraph,
) -> Result<()> {
    let dir = project_path.join(".codenav");
    std::fs::create_dir_all(&dir)?;

    let persisted = PersistedProgress {
        progress: progress.clone(),
        visited_entities: visited_to_records(visited, kg),
    };

    let json = serde_json::to_string_pretty(&persisted)?;
    std::fs::write(dir.join("progress.json"), json)?;

    Ok(())
}

/// Load progress from .codenav/progress.json if it exists.
/// Tries new format (PersistedProgress) first, falls back to old format.
#[allow(dead_code)]
pub fn load_progress(project_path: &Path) -> Option<Progress> {
    let path = project_path.join(".codenav").join("progress.json");
    let content = std::fs::read_to_string(path).ok()?;
    // Try new format first
    if let Ok(persisted) = serde_json::from_str::<PersistedProgress>(&content) {
        return Some(persisted.progress);
    }
    // Fall back to old format
    serde_json::from_str(&content).ok()
}

/// Load full persisted progress including visited entities.
pub fn load_persisted_progress(project_path: &Path) -> Option<PersistedProgress> {
    let path = project_path.join(".codenav").join("progress.json");
    let content = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

/// Load concepts from .codenav/concepts/manifest.json if it exists.
#[allow(dead_code)]
pub fn load_concepts(project_path: &Path) -> Option<Vec<Concept>> {
    let path = project_path
        .join(".codenav")
        .join("concepts")
        .join("manifest.json");
    let content = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_concepts() -> Vec<Concept> {
        vec![
            Concept {
                id: 0,
                name: "concept_a".into(),
                entity_ids: vec![0, 1, 2],
                file_paths: vec![PathBuf::from("src/a.rs")],
            },
            Concept {
                id: 1,
                name: "concept_b".into(),
                entity_ids: vec![3, 4],
                file_paths: vec![PathBuf::from("src/b.rs")],
            },
            Concept {
                id: 2,
                name: "concept_c".into(),
                entity_ids: vec![5],
                file_paths: vec![PathBuf::from("src/c.rs")],
            },
        ]
    }

    #[test]
    fn test_recompute_progress_none_visited() {
        let visited = HashSet::new();
        let concepts = make_concepts();
        let (completed, visited_count) = recompute_progress(&visited, &concepts, 10);
        assert_eq!(completed, 0);
        assert_eq!(visited_count, 0);
    }

    #[test]
    fn test_recompute_progress_partial() {
        let mut visited = HashSet::new();
        visited.insert(0);
        visited.insert(1);
        // concept_a needs {0,1,2} — not complete (missing 2)
        let concepts = make_concepts();
        let (completed, visited_count) = recompute_progress(&visited, &concepts, 10);
        assert_eq!(completed, 0);
        assert_eq!(visited_count, 2);
    }

    #[test]
    fn test_recompute_progress_one_complete() {
        let mut visited = HashSet::new();
        visited.insert(0);
        visited.insert(1);
        visited.insert(2); // concept_a {0,1,2} now complete
        let concepts = make_concepts();
        let (completed, visited_count) = recompute_progress(&visited, &concepts, 10);
        assert_eq!(completed, 1);
        assert_eq!(visited_count, 3);
    }

    #[test]
    fn test_recompute_progress_all_complete() {
        let mut visited = HashSet::new();
        for i in 0..=5 {
            visited.insert(i);
        }
        let concepts = make_concepts();
        let (completed, visited_count) = recompute_progress(&visited, &concepts, 10);
        assert_eq!(completed, 3);
        assert_eq!(visited_count, 6);
    }

    #[test]
    fn test_recompute_progress_capped_at_total() {
        let mut visited = HashSet::new();
        for i in 0..20 {
            visited.insert(i);
        }
        let concepts = make_concepts();
        let (_, visited_count) = recompute_progress(&visited, &concepts, 10);
        assert_eq!(visited_count, 10); // Capped at entities_total
    }

    #[test]
    fn test_visited_to_records_and_back() {
        // This test can't fully test resolve_visited_entities without a real KnowledgeGraph,
        // but we can test visited_to_records serialization logic.
        // With no KG, visited_to_records just returns empty (entities can't be looked up).
        let visited: HashSet<EntityId> = [0, 1, 2].iter().copied().collect();
        // Without a real KG, entity_by_id returns None, so records will be empty.
        // This tests the degenerate case.
        let kg = KnowledgeGraph::empty();
        let records = visited_to_records(&visited, &kg);
        assert!(records.is_empty()); // No entities in empty KG
    }

    #[test]
    fn test_persisted_progress_serialization() {
        let pp = PersistedProgress {
            progress: Progress::new(5, 20),
            visited_entities: vec![
                VisitedRecord {
                    file_path: PathBuf::from("src/a.rs"),
                    symbol_name: "foo".into(),
                },
            ],
        };
        let json = serde_json::to_string(&pp).unwrap();
        let deserialized: PersistedProgress = serde_json::from_str(&json).unwrap();
        assert_eq!(deserialized.progress.concepts_total, 5);
        assert_eq!(deserialized.progress.entities_total, 20);
        assert_eq!(deserialized.visited_entities.len(), 1);
        assert_eq!(deserialized.visited_entities[0].symbol_name, "foo");
    }
}
