//! Which runs a bulk cleanup ("Clear all sessions", the Storage tab) must keep.
//! One SQL predicate so every bulk path keeps the same runs for the same reason.

/// A run the user asked to keep: pinned, protected or archived.
fn held_sql(alias: &str) -> String {
    format!("({alias}.pinned = 1 OR {alias}.protected = 1 OR {alias}.archived_at IS NOT NULL)")
}

/// SQL expression over the `runs` row aliased `alias`: NULL when bulk cleanup may trash
/// the run, otherwise why it is kept: 'running' | 'pinned' | 'protected' | 'archived' | 'tree'.
pub(crate) fn keep_reason_sql(alias: &str) -> String {
    // Trashing a conductor takes its workers along, so a held member keeps the whole tree.
    let conductor = format!("{alias}_keep_c");
    let worker = format!("{alias}_keep_w");
    format!(
        "(CASE \
           WHEN {alias}.status = 'running' THEN 'running' \
           WHEN {alias}.pinned = 1 THEN 'pinned' \
           WHEN {alias}.protected = 1 THEN 'protected' \
           WHEN {alias}.archived_at IS NOT NULL THEN 'archived' \
           WHEN EXISTS (SELECT 1 FROM runs {conductor} \
                        WHERE {conductor}.id = {alias}.conductor_run_id AND {held_c}) \
             OR EXISTS (SELECT 1 FROM runs {worker} \
                        WHERE {worker}.conductor_run_id = {alias}.id \
                          AND {worker}.deleted_at IS NULL AND {held_w}) \
             THEN 'tree' \
           ELSE NULL END)",
        held_c = held_sql(&conductor),
        held_w = held_sql(&worker),
    )
}

#[cfg(test)]
#[path = "run_keep_tests.rs"]
mod tests;
