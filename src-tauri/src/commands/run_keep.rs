//! Which runs a bulk cleanup ("Clear all sessions", the Storage tab) must keep.
//! One SQL predicate so every bulk path keeps the same runs for the same reason.

/// A run that keeps itself and its tree: running, pinned, protected or archived.
fn holds_sql(alias: &str) -> String {
    format!(
        "({alias}.status = 'running' OR {alias}.pinned = 1 OR {alias}.protected = 1 OR {alias}.archived_at IS NOT NULL)"
    )
}

/// SQL expression over the `runs` row aliased `alias`: NULL when bulk cleanup may trash
/// the run, otherwise why it is kept: 'running' | 'pinned' | 'protected' | 'archived' | 'tree'.
pub(crate) fn keep_reason_sql(alias: &str) -> String {
    // Trashing a conductor takes its workers along, so one holding member keeps the
    // whole tree: its conductor, a sibling worker or one of its own workers.
    let m = format!("{alias}_keep_m");
    format!(
        "(CASE \
           WHEN {alias}.status = 'running' THEN 'running' \
           WHEN {alias}.pinned = 1 THEN 'pinned' \
           WHEN {alias}.protected = 1 THEN 'protected' \
           WHEN {alias}.archived_at IS NOT NULL THEN 'archived' \
           WHEN EXISTS (SELECT 1 FROM runs {m} \
                        WHERE {m}.id <> {alias}.id AND {m}.deleted_at IS NULL AND {holds} \
                          AND ({m}.id = {alias}.conductor_run_id \
                               OR {m}.conductor_run_id = {alias}.id \
                               OR {m}.conductor_run_id = {alias}.conductor_run_id)) \
             THEN 'tree' \
           ELSE NULL END)",
        holds = holds_sql(&m),
    )
}

#[cfg(test)]
#[path = "run_keep_tests.rs"]
mod tests;
