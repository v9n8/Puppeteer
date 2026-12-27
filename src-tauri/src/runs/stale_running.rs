//! A resume that reads its run `running` used to refuse ("Run is already
//! active"). With nothing left to end it (a final write that never landed, a
//! failed start's flip that failed too), the row stayed `running` and the run
//! could not be resumed until the next launch.
//!
//! Such a row is stale when nothing in this process drives the run: no
//! registry entry, no drain of it (alive or in its tail), no other claim. The
//! resume's claim already proves the last two parts of that (`claim::take`
//! refuses another claim and waits out a tail); [`repair`] checks the rest,
//! then ends the row so the resume's conditional mark can win.

use crate::db::Db;
use crate::remote::RemoteBus;
use crate::runs::{claim, final_write, finishing, RunRegistry};

/// Ends a stale `running` row: with the final write parked for the retry
/// when there is one and it lands (`final_write`), else as `cancelled`; `end_reason` is
/// left as it is (the resume's mark rewrites it). Refused with
/// [`claim::ALREADY_ACTIVE`] while the run is registered or a drain of it is
/// alive (a Stop before its tail: that drain ends it). Announces a log change
/// on `bus` when it ends the row.
pub(crate) async fn repair(db: &Db, registry: &RunRegistry, run_id: &str, bus: Option<&RemoteBus>) -> Result<(), String> {
    let (table, pending) = {
        let reg = registry.lock().await;
        if reg.contains_key(run_id) || finishing::drain_alive(&reg, run_id) {
            return Err(claim::ALREADY_ACTIVE.into());
        }
        (claim::table_of(&reg), finishing::pending(&reg, run_id))
    };
    // Taken over from the retry task, which stops on its next wake. Both
    // landing is harmless: the values are the same.
    let landed = match &pending {
        Some((generation, write)) => {
            let written = final_write::apply(db, run_id, write).await.map_err(|e| e.to_string())?;
            finishing::clear_pending(table, run_id, *generation);
            written.rows_affected() > 0
        }
        None => false,
    };
    // No parked write, or one that landed on nothing (a newer turn's start is
    // past its guard): the row still has to stop reading `running`.
    let cancelled = if landed {
        false
    } else {
        sqlx::query("UPDATE runs SET status = 'cancelled', finished_at = ? WHERE id = ? AND status = 'running'")
            .bind(crate::conductor::turn_key::stamp())
            .bind(run_id)
            .execute(db)
            .await
            .map_err(|e| e.to_string())?
            .rows_affected()
            > 0
    };
    // A Remote replay parked on this run waits for its turn's end, which a
    // stale row never sends: announce the change, as a landed final write does.
    if landed || cancelled {
        crate::runs::log_changed::publish(bus, run_id);
    }
    tracing::info!(event = "run_stale_running_repaired", run_id = %run_id, pending = pending.is_some());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote::RemoteRunEvent;
    use crate::runs::busy_db_tests::{busy_db, running_row};
    use crate::runs::final_write::FinalWrite;
    use crate::runs::new_registry;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    const MARK: &str = "UPDATE runs SET status = 'running' WHERE id = ? AND status != 'running'";

    async fn status_of(db: &Db, run_id: &str) -> String {
        sqlx::query_scalar("SELECT status FROM runs WHERE id = ?").bind(run_id).fetch_one(db).await.unwrap()
    }

    #[tokio::test]
    async fn a_stale_running_row_is_repaired() {
        let busy = busy_db(Duration::from_secs(1)).await;
        running_row(&busy.db, "sr-stale").await;
        let registry = new_registry();
        let _claim = claim::take(&registry, "sr-stale").await.unwrap();
        repair(&busy.db, &registry, "sr-stale", None).await.unwrap();
        let (status, finished_at): (String, Option<String>) =
            sqlx::query_as("SELECT status, finished_at FROM runs WHERE id = 'sr-stale'").fetch_one(&busy.db).await.unwrap();
        assert_eq!(status, "cancelled");
        assert!(finished_at.is_some());
        assert_eq!(claim::won(sqlx::query(MARK).bind("sr-stale").execute(&busy.db).await), Ok(()));
    }

    /// The final write the retry task holds is applied instead, the pending
    /// write is cleared and the task ends without writing again.
    #[tokio::test]
    async fn a_pending_final_write_is_applied_by_the_repair() {
        let busy = busy_db(Duration::from_secs(1)).await;
        running_row(&busy.db, "sr-pending").await;
        let registry = new_registry();
        let table = claim::table_of(&*registry.lock().await);
        let write = FinalWrite {
            status: "done",
            finished_at: chrono::Utc::now().to_rfc3339(),
            output_path: "/tmp/sr.log".into(),
            guard_at: chrono::Utc::now().to_rfc3339(),
            end_reason: None,
        };
        static SLOW: [Duration; 1] = [Duration::from_millis(200)];
        let task = final_write::spawn_retry(busy.db.clone(), registry.clone(), table, "sr-pending".into(), 7, write, &SLOW, None);
        repair(&busy.db, &registry, "sr-pending", None).await.unwrap();
        assert_eq!(status_of(&busy.db, "sr-pending").await, "done");
        assert!(finishing::pending(&*registry.lock().await, "sr-pending").is_none());
        tokio::time::timeout(Duration::from_secs(1), task).await.expect("the task ends").unwrap();
    }

    /// A parked write that lands on nothing (a newer turn's `started_at` is
    /// past its guard) still leaves the row resumable: it ends `cancelled`.
    #[tokio::test]
    async fn a_pending_write_that_lands_on_nothing_falls_back_to_cancelled() {
        let busy = busy_db(Duration::from_secs(1)).await;
        running_row(&busy.db, "sr-superseded").await;
        let guard_at = chrono::Utc::now().to_rfc3339();
        tokio::time::sleep(Duration::from_millis(5)).await;
        sqlx::query("UPDATE runs SET started_at = ? WHERE id = 'sr-superseded'")
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(&busy.db)
            .await
            .unwrap();
        let registry = new_registry();
        let table = claim::table_of(&*registry.lock().await);
        let write = FinalWrite { status: "done", finished_at: guard_at.clone(), output_path: "/tmp/sr.log".into(), guard_at, end_reason: None };
        finishing::park_pending(table, "sr-superseded", 9, write);
        repair(&busy.db, &registry, "sr-superseded", None).await.unwrap();
        assert_eq!(status_of(&busy.db, "sr-superseded").await, "cancelled");
        assert!(finishing::pending(&*registry.lock().await, "sr-superseded").is_none());
        assert_eq!(claim::won(sqlx::query(MARK).bind("sr-superseded").execute(&busy.db).await), Ok(()));
    }

    /// A drain still alive (a Stop removed its entry before its tail) is not
    /// stale: refused as before, the row untouched.
    #[tokio::test]
    async fn a_live_drain_is_not_stale() {
        let busy = busy_db(Duration::from_secs(1)).await;
        running_row(&busy.db, "sr-live").await;
        let registry = new_registry();
        let life = finishing::begin(&registry, "sr-live", 8).await;
        assert_eq!(repair(&busy.db, &registry, "sr-live", None).await, Err(claim::ALREADY_ACTIVE.to_string()));
        assert_eq!(status_of(&busy.db, "sr-live").await, "running");
        drop(life);
    }

    /// The resume's critical section (claim, status read, repair, mark,
    /// spawn): a stale row spawns once, where it used to be refused.
    #[tokio::test]
    async fn a_resume_of_a_stale_run_spawns() {
        let busy = busy_db(Duration::from_secs(1)).await;
        running_row(&busy.db, "sr-resume").await;
        let registry = new_registry();
        let spawned = Arc::new(AtomicUsize::new(0));
        let resume = async {
            let _claim = claim::take(&registry, "sr-resume").await?;
            if status_of(&busy.db, "sr-resume").await == "running" {
                repair(&busy.db, &registry, "sr-resume", None).await?;
            }
            claim::won(sqlx::query(MARK).bind("sr-resume").execute(&busy.db).await)?;
            spawned.fetch_add(1, Ordering::SeqCst);
            Ok::<(), String>(())
        };
        assert_eq!(resume.await, Ok(()));
        assert_eq!(spawned.load(Ordering::SeqCst), 1);
        assert_eq!(status_of(&busy.db, "sr-resume").await, "running");
    }

    /// The run ids of the `LogChanged` events `rx` holds.
    fn log_changes(rx: &mut tokio::sync::broadcast::Receiver<RemoteRunEvent>) -> Vec<String> {
        std::iter::from_fn(|| rx.try_recv().ok())
            .filter_map(|ev| match ev {
                RemoteRunEvent::LogChanged { run_id } => Some(run_id),
                _ => None,
            })
            .collect()
    }

    /// A Remote replay parked on the run waits for its turn's end, which a
    /// stale row never sends: a repair that ends the row (cancelled, or its
    /// parked final write landed) announces a log change; one that changes
    /// nothing, or is refused, announces none.
    #[tokio::test]
    async fn a_repair_that_ends_the_row_announces_a_log_change() {
        let busy = busy_db(Duration::from_secs(1)).await;
        let registry = new_registry();
        let bus = RemoteBus::new();
        let mut rx = bus.subscribe();

        running_row(&busy.db, "sr-announce").await;
        repair(&busy.db, &registry, "sr-announce", Some(&bus)).await.unwrap();
        assert_eq!(status_of(&busy.db, "sr-announce").await, "cancelled");
        assert_eq!(log_changes(&mut rx), ["sr-announce"]);

        running_row(&busy.db, "sr-announce-landed").await;
        let table = claim::table_of(&*registry.lock().await);
        let now = chrono::Utc::now().to_rfc3339();
        let write = FinalWrite { status: "done", finished_at: now.clone(), output_path: "/tmp/sr.log".into(), guard_at: now, end_reason: None };
        finishing::park_pending(table, "sr-announce-landed", 11, write);
        repair(&busy.db, &registry, "sr-announce-landed", Some(&bus)).await.unwrap();
        assert_eq!(status_of(&busy.db, "sr-announce-landed").await, "done");
        assert_eq!(log_changes(&mut rx), ["sr-announce-landed"], "one change for the landed write");

        // The row no longer reads `running` (ended meanwhile): nothing changed.
        running_row(&busy.db, "sr-announce-ended").await;
        sqlx::query("UPDATE runs SET status = 'done' WHERE id = 'sr-announce-ended'").execute(&busy.db).await.unwrap();
        repair(&busy.db, &registry, "sr-announce-ended", Some(&bus)).await.unwrap();
        assert!(log_changes(&mut rx).is_empty(), "no row changed");

        running_row(&busy.db, "sr-announce-live").await;
        let life = finishing::begin(&registry, "sr-announce-live", 12).await;
        assert!(repair(&busy.db, &registry, "sr-announce-live", Some(&bus)).await.is_err());
        assert!(log_changes(&mut rx).is_empty(), "a refused repair announces nothing");
        drop(life);
    }

    /// Resume needs an AppHandle, so check in the source that it repairs a
    /// `running` row after its claim and before its conditional mark, instead
    /// of refusing.
    #[test]
    fn resume_repairs_instead_of_refusing() {
        let src = concat!(include_str!("../commands/runs/start.rs"), include_str!("../commands/runs/cancel.rs"), include_str!("../commands/runs/send.rs"), include_str!("../commands/runs/account.rs"), include_str!("../commands/runs/resume.rs"), include_str!("../commands/runs.rs")).replace("\r\n", "\n");
        let body = &src[src.find("pub(crate) async fn resume_run_with(").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let claim = body.find("let claim = crate::runs::claim::take(&registry, &run_id).await?;").expect("claim");
        let repair = body.find("crate::runs::stale_running::repair(db.inner(), &registry, &run_id, app.try_state::<crate::remote::RemoteBus>().as_deref()).await?;").expect("repair");
        let mark = body.find("sqlx::query(&mark_running)").expect("mark");
        assert!(claim < repair && repair < mark);
        assert!(body[..repair].ends_with("if status == \"running\" {\n        "), "only for a `running` row");
        assert!(!body.contains("return Err(\"Run is already active\".to_string());"));
    }
}
