//! The history side of a kind's Codex floor: a [`super::Change`] records the
//! floor's old and new value, so a revert or a model turned off that drops a
//! floor reads apart from one that left it alone.

use serde::{Deserialize, Serialize};

use super::CodexMove;
use crate::runs::routing::policy::{CodexTier, KindRule};

/// A move of a kind's Codex floor; `None` = no floor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodexFloorMove {
    pub from: Option<CodexTier>,
    pub to: Option<CodexTier>,
}

/// The Codex part of a [`super::diff`] change: `Some` when the Codex tier or
/// its floor differs; `floor` is `Some` only when the floor does. A floor-only
/// change keeps `from == to`.
pub(super) fn codex_move(before: Option<&KindRule>, after: &KindRule) -> Option<CodexMove> {
    let codex = before.and_then(|r| r.codex.clone());
    let floor = before.and_then(|r| r.codex_floor.clone());
    let floor = (floor != after.codex_floor).then(|| CodexFloorMove { from: floor, to: after.codex_floor.clone() });
    (codex != after.codex || floor.is_some()).then(|| CodexMove { from: codex, to: after.codex.clone(), floor })
}

#[cfg(test)]
mod tests {
    use super::super::{apply, diff, Change};
    use super::*;

    /// A dev database's table (before the Codex floor existed), as stored.
    const OLD_TABLE: &str = r#"[{"kind":"search","tier":{"model":"sonnet","effort":"low"},"floor":{"model":"sonnet","effort":"low"}},{"kind":"implement","tier":{"model":"opus","effort":"medium"},"floor":{"model":"opus","effort":"medium"},"codex":{"model":"gpt-6.3-astra","effort":"medium"}},{"kind":"other","tier":null,"floor":null}]"#;

    /// A dev database's `changes_json` of the version that seeded the Codex section.
    const OLD_CHANGES: &str = r#"[{"kind":"implement","from":{"model":"opus","effort":"medium"},"to":{"model":"opus","effort":"medium"},"basis":null,"floor":{"model":"opus","effort":"medium"},"codex":{"from":null,"to":{"model":"gpt-6.3-astra","effort":"medium"}}}]"#;

    fn tier(model: &str, effort: &str) -> CodexTier {
        CodexTier { model: Some(model.into()), effort: effort.into() }
    }

    fn with_floors(floor: impl Fn(&str) -> Option<CodexTier>) -> Vec<KindRule> {
        let mut table: Vec<KindRule> = serde_json::from_str(OLD_TABLE).unwrap();
        for rule in table.iter_mut() {
            rule.codex_floor = floor(&rule.kind);
        }
        table
    }

    #[test]
    fn a_codex_floor_reads_from_old_tables_and_writes_only_when_set() {
        let table: Vec<KindRule> = serde_json::from_str(OLD_TABLE).unwrap();
        assert!(table.iter().all(|r| r.codex_floor.is_none()));
        assert_eq!(serde_json::to_string(&table).unwrap(), OLD_TABLE, "no floor, today's bytes");
        let floored = with_floors(|kind| (kind == "implement").then(|| tier("gpt-x", "high")));
        let json = serde_json::to_string(&floored).unwrap();
        assert!(json.contains(r#""codex":{"model":"gpt-6.3-astra","effort":"medium"},"codex_floor":{"model":"gpt-x","effort":"high"}}"#), "{json}");
        assert_eq!(serde_json::from_str::<Vec<KindRule>>(&json).unwrap(), floored);
    }

    /// An effort-only cell writes no `model` key and reads back the same, in a
    /// table and in a version's changes; a cell with a model keeps its bytes.
    #[test]
    fn an_effort_only_cell_round_trips_without_a_model_key() {
        for cell in [r#"{"model":"x","effort":"low"}"#, r#"{"effort":"low"}"#] {
            let json = format!(r#"[{{"kind":"search","tier":null,"floor":null,"codex":{cell}}}]"#);
            let table: Vec<KindRule> = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&table).unwrap(), json);
        }
        let table: Vec<KindRule> = serde_json::from_str(r#"[{"kind":"search","tier":null,"floor":null,"codex":{"effort":"low"}}]"#).unwrap();
        assert_eq!(table[0].codex, Some(CodexTier { model: None, effort: "low".into() }));
        let changes = r#"[{"kind":"search","from":null,"to":null,"basis":null,"codex":{"from":{"model":"gpt-head","effort":"low"},"to":{"effort":"low"},"floor":{"from":{"model":"gpt-head","effort":"low"},"to":null}}}]"#;
        let read: Vec<Change> = serde_json::from_str(changes).unwrap();
        let to = read[0].codex.as_ref().and_then(|m| m.to.clone());
        assert_eq!(to, Some(CodexTier { model: None, effort: "low".into() }));
        assert_eq!(serde_json::to_string(&read).unwrap(), changes);
    }

    #[test]
    fn old_changes_json_reads_and_moves_without_a_floor_write_as_before() {
        let changes: Vec<Change> = serde_json::from_str(OLD_CHANGES).unwrap();
        assert_eq!(changes[0].codex.as_ref().map(|m| m.floor.clone()), Some(None));
        assert_eq!(serde_json::to_string(&changes).unwrap(), OLD_CHANGES);
    }

    /// A floor-only edit is a change of its own, the Codex tier the same on
    /// both sides; applying the diff gives the edited table back.
    #[test]
    fn diff_records_a_codex_floor_only_change() {
        let before = with_floors(|kind| (kind == "implement").then(|| tier("gpt-6.3-astra", "medium")));
        let after = with_floors(|kind| (kind == "implement").then(|| tier("gpt-6.3-astra", "low")));
        let changes = diff(&before, &after);
        assert_eq!(changes.len(), 1);
        let astra = Some(tier("gpt-6.3-astra", "medium"));
        let floor = Some(CodexFloorMove { from: astra.clone(), to: Some(tier("gpt-6.3-astra", "low")) });
        assert_eq!(changes[0].codex, Some(CodexMove { from: astra.clone(), to: astra, floor }));
        assert_eq!((changes[0].kind.as_str(), changes[0].from, changes[0].floor), ("implement", changes[0].to, None));
        assert_eq!(apply(&before, &changes), after);
        let json = serde_json::to_string(&changes).unwrap();
        assert!(json.contains(r#""floor":{"from":{"model":"gpt-6.3-astra","effort":"medium"},"to":{"model":"gpt-6.3-astra","effort":"low"}}"#), "{json}");
    }

    /// Going back to a version made before the Codex floor drops each floor,
    /// and the log says so.
    #[test]
    fn a_revert_records_the_codex_floors_it_drops() {
        let old: Vec<KindRule> = serde_json::from_str(OLD_TABLE).unwrap();
        let seeded = with_floors(|kind| (kind == "implement").then(|| tier("gpt-6.3-astra", "medium")));
        let back = diff(&seeded, &old);
        assert_eq!(back.len(), 1);
        let floor = back[0].codex.as_ref().and_then(|m| m.floor.clone());
        assert_eq!(floor, Some(CodexFloorMove { from: Some(tier("gpt-6.3-astra", "medium")), to: None }));
        assert_eq!(apply(&seeded, &back), old);
        assert!(diff(&seeded, &seeded).is_empty());
    }
}
