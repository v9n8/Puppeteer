//! Which of a conductor's workers a tool argument names (CF-04).
//!
//! After an auto-compact a conductor may remember a worker only by the first
//! characters of its id. A unique prefix of at least `MIN_PREFIX` characters is
//! resolved to the full id; anything else is refused, with a "did you mean"
//! hint when the first `MIN_PREFIX` characters point at one worker. Only the
//! conductor's own workers are ever looked at, so ownership stays mandatory.

use serde_json::Value;

use super::ConductorState;

pub(super) const MIN_PREFIX: usize = 8;
const MAX_CANDIDATES: usize = 5;

/// The full id of the worker of `conductor_run_id` that `raw` names: the full id
/// itself or a unique prefix of at least `MIN_PREFIX` chars.
pub(super) fn resolve_owned(
    conductor: &ConductorState,
    conductor_run_id: &str,
    raw: &str,
) -> Result<String, String> {
    if conductor.owns_worker(conductor_run_id, raw) {
        return Ok(raw.to_string());
    }
    let owned = conductor
        .session(conductor_run_id)
        .map(|s| s.worker_ids)
        .unwrap_or_default();
    if raw.chars().count() < MIN_PREFIX {
        return Err(format!(
            "worker id {raw} is too short: give the full id or its first {MIN_PREFIX}+ characters"
        ));
    }
    let matches: Vec<&String> = owned.iter().filter(|w| w.starts_with(raw)).collect();
    match matches.as_slice() {
        [one] => return Ok((*one).clone()),
        [] => {}
        many => {
            let shown: Vec<&str> = many.iter().take(MAX_CANDIDATES).map(|w| w.as_str()).collect();
            return Err(format!(
                "worker id {raw} matches {} of your workers: {}; give more characters",
                many.len(),
                shown.join(", ")
            ));
        }
    }
    // Never substitute here: a mangled id (e.g. zero-padded) only gets a hint.
    let head = match raw.char_indices().nth(MIN_PREFIX) {
        Some((i, _)) => &raw[..i],
        None => raw,
    };
    let mut near = owned.iter().filter(|w| w.starts_with(head));
    match (near.next(), near.next()) {
        (Some(full), None) => Err(format!(
            "worker {raw} is not owned by this session; did you mean {full}?"
        )),
        _ => Err(format!("worker {raw} is not owned by this session")),
    }
}

/// `resolve_owned` for each string entry of a `worker_ids` array; non-string
/// entries are skipped and the first bad entry fails the whole list.
pub(super) fn resolve_owned_ids(
    conductor: &ConductorState,
    conductor_run_id: &str,
    raw: &[Value],
) -> Result<Vec<String>, String> {
    raw.iter()
        .filter_map(|v| v.as_str())
        .map(|s| resolve_owned(conductor, conductor_run_id, s))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const W1: &str = "3e9d9b14-1111-4aaa-8bbb-000000000001";
    const W2: &str = "7c2f0a55-2222-4aaa-8bbb-000000000002";
    const OTHER: &str = "9d0e1f22-3333-4aaa-8bbb-000000000003";

    fn state(ids: &[&str]) -> ConductorState {
        let cst = ConductorState::new();
        cst.register_session("c", "p1", 10);
        for id in ids {
            assert!(cst.add_worker("c", id, 0));
        }
        cst.register_session("c2", "p1", 10);
        assert!(cst.add_worker("c2", OTHER, 0));
        cst
    }

    #[test]
    fn a_full_owned_id_resolves_to_itself() {
        let cst = state(&[W1, W2]);
        assert_eq!(resolve_owned(&cst, "c", W1).unwrap(), W1);
        assert_eq!(resolve_owned(&cst, "c", W2).unwrap(), W2);
    }

    #[test]
    fn a_unique_8_char_prefix_resolves_to_the_full_id() {
        let cst = state(&[W1, W2]);
        assert_eq!(resolve_owned(&cst, "c", "3e9d9b14").unwrap(), W1);
        assert_eq!(resolve_owned(&cst, "c", "7c2f0a55-2222").unwrap(), W2);
    }

    #[test]
    fn an_ambiguous_prefix_names_the_count_and_at_most_five_candidates() {
        let ids: Vec<String> = (0..6).map(|i| format!("abcdef12-0000-4aaa-8bbb-00000000000{i}")).collect();
        let refs: Vec<&str> = ids.iter().map(|s| s.as_str()).collect();
        let cst = state(&refs);
        let err = resolve_owned(&cst, "c", "abcdef12").unwrap_err();
        assert!(err.contains("matches 6 of your workers"), "{err}");
        assert_eq!(ids.iter().filter(|id| err.contains(id.as_str())).count(), 5, "{err}");
    }

    #[test]
    fn an_unknown_id_or_prefix_is_refused() {
        let cst = state(&[W1]);
        for raw in ["00000000", "00000000-1111-4aaa-8bbb-000000000001"] {
            assert_eq!(
                resolve_owned(&cst, "c", raw).unwrap_err(),
                format!("worker {raw} is not owned by this session")
            );
        }
    }

    #[test]
    fn a_prefix_shorter_than_8_chars_is_refused() {
        let cst = state(&[W1]);
        let err = resolve_owned(&cst, "c", "3e9d9b1").unwrap_err();
        assert!(err.contains("too short"), "{err}");
        assert!(!err.contains(W1), "{err}");
    }

    #[test]
    fn a_zero_padded_id_gets_did_you_mean_and_is_not_substituted() {
        let cst = state(&[W1, W2]);
        let raw = "3e9d9b14-0000-0000-0000-000000000000";
        assert_eq!(
            resolve_owned(&cst, "c", raw).unwrap_err(),
            format!("worker {raw} is not owned by this session; did you mean {W1}?")
        );
    }

    #[test]
    fn another_conductors_worker_is_refused_by_full_id_and_by_prefix() {
        let cst = state(&[W1]);
        for raw in [OTHER, "9d0e1f22", "9d0e1f22-0000-0000-0000-000000000000"] {
            let err = resolve_owned(&cst, "c", raw).unwrap_err();
            assert_eq!(err, format!("worker {raw} is not owned by this session"));
        }
        assert_eq!(resolve_owned(&cst, "c2", "9d0e1f22").unwrap(), OTHER);
    }

    #[test]
    fn a_worker_ids_list_resolves_each_entry_and_one_bad_entry_fails_it() {
        let cst = state(&[W1, W2]);
        let ok = resolve_owned_ids(&cst, "c", &[json!(W1), json!("7c2f0a55"), json!(42)]).unwrap();
        assert_eq!(ok, vec![W1.to_string(), W2.to_string()]);
        let err = resolve_owned_ids(&cst, "c", &[json!(W1), json!("00000000")]).unwrap_err();
        assert_eq!(err, "worker 00000000 is not owned by this session");
    }
}
