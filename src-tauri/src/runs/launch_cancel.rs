//! A Stop that lands while a start or resume is still launching: after its
//! claim (`claim`), before its sidecar is in the registry. The Stop finds no
//! entry, so it only writes `cancelled` and flags the launch's claim
//! (`claim::cancel_launch`); without this the launch went on to mark the row
//! `running`, register and drain a run the user had stopped.
//!
//! Every spawn site inserts through [`register`], called after
//! `process_tree::adopt`: on Windows the kill below needs the job that adopt
//! made, or only `node` dies and the CLI it started is orphaned.

use crate::db::Db;
use crate::runs::generation::RegistryGen;
use crate::runs::{RunHandles, RunRegistry};

/// The launch's registry insert, unless a Stop flagged it meanwhile. Decided
/// under the registry lock, which `begin_stop` takes too: the Stop either finds
/// the entry (a normal Stop) or flagged the launch before this point.
/// Ok(false): stopped. Its process tree is killed, nothing is registered, the
/// row is `cancelled`; the caller returns `Ok(())` and spawns no drain.
pub(crate) async fn register(registry: &RunRegistry, db: &Db, run_id: &str, handles: RunHandles) -> Result<bool, String> {
    let mut reg = registry.lock().await;
    if !super::claim::cancelled_in(&reg, run_id) {
        reg.register(run_id.to_string(), handles)?;
        return Ok(true);
    }
    drop(reg);
    tracing::info!(event = "launch_stopped", run_id = %run_id, generation = handles.generation);
    // One call for every OS: a Unix process group, the Windows job.
    if let Some(pgid) = handles.pgid {
        super::sidecar::kill_process_group(pgid);
    }
    let generation = handles.generation;
    // `kill_on_drop` ends the sidecar itself; its guards go with it.
    drop(handles);
    // No drain runs for this spawn, so forget what it recorded for one.
    super::warm_idle::take_quiet(generation);
    settle(db, run_id).await?;
    Ok(false)
}

/// A stopped launch's row ends `cancelled`: its `running` mark may have landed
/// after the Stop's own write. The Stop already counted as user activity.
pub(crate) async fn settle(db: &Db, run_id: &str) -> Result<(), String> {
    super::cancel_row::mark_cancelled(db, run_id, false, &chrono::Utc::now().to_rfc3339()).await
}

#[cfg(test)]
#[path = "launch_cancel_tests.rs"]
mod tests;
