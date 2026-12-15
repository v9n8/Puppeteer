//! QO-08: strong signals about delegated work that a later call gives, read by
//! the recorder from the stream it already gets (no model call).
//!
//! - A check's verdict (QO-FR08-04): the policy asks a check sub-agent
//!   (`review`, `test`) to end with `Verdict: PASS` or `Verdict: FAIL`. The
//!   verdict judges the sub-agent `implement` work of the same run made since
//!   the check verdict before that work ([`record_verdict`]). Only a foreground
//!   call's reply is read; a background one's comes in a notification with no
//!   text.
//! - A rework (QO-FR08-05): a description starting `[kind] rework:` sends the
//!   nearest earlier sub-agent work of that kind in the run back.
//!
//! Both are written by `run_id`, so they reach work recorded by an earlier
//! drain. "Earlier" is the insertion order (`rowid`): `created_at` strings of
//! calls in one message can tie.

use serde_json::Value;

use super::record::last_labelled_word;
use crate::db::Db;

/// What a check's last `Verdict:` line says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Fail,
}

impl Verdict {
    pub fn as_str(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Fail => "fail",
        }
    }
}

/// The LAST line that starts with `Verdict:`, read like a worker's
/// `Verification:` line. No line, `NONE` or another word → no verdict.
pub fn parse_verdict(text: &str) -> Option<Verdict> {
    match last_labelled_word(text, "Verdict:")?.as_str() {
        "PASS" => Some(Verdict::Pass),
        "FAIL" => Some(Verdict::Fail),
        _ => None,
    }
}

/// The verdict in a `tool_result` block's reply: its `content` is a string or a
/// list of text blocks.
pub fn verdict_of(block: &Value) -> Option<Verdict> {
    match block.get("content")? {
        Value::String(text) => parse_verdict(text),
        Value::Array(parts) => {
            let text: Vec<&str> = parts
                .iter()
                .filter(|p| p.get("type").and_then(Value::as_str) == Some("text"))
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect();
            parse_verdict(&text.join("\n"))
        }
        _ => None,
    }
}

/// `[kind] rework: …`, any case, spaces allowed around `rework`.
pub fn is_rework(description: &str) -> bool {
    let Some(rest) = description.trim_start().strip_prefix('[') else { return false };
    let Some(end) = rest.find(']') else { return false };
    let after = rest[end + 1..].trim_start();
    after.get(..6).is_some_and(|word| word.eq_ignore_ascii_case("rework")) && after[6..].trim_start().starts_with(':')
}

/// Store a check row's own verdict and judge the `implement` sub-agent rows of
/// its run that the check looked at. Only a check (`review`, `test`) gives a
/// verdict (QO-FR08-04): another kind's `Verdict:` line is ignored.
///
/// The window starts after the last verdict made before the last `implement`
/// row ahead of the check, so checks with no new `implement` work between them
/// (two started together, either one finishing first) judge the same rows. A
/// FAIL stays: a later PASS on the same rows never turns it into a success, and
/// `judged_by` keeps the check that failed them.
pub async fn record_verdict(db: &Db, run_id: &str, row_id: &str, verdict: Verdict) -> Result<(), sqlx::Error> {
    let stored = sqlx::query("UPDATE routing_decisions SET verdict = ? WHERE id = ? AND task_kind IN ('review', 'test')")
        .bind(verdict.as_str())
        .bind(row_id)
        .execute(db)
        .await?;
    if stored.rows_affected() == 0 {
        return Ok(());
    }
    sqlx::query(
        "UPDATE routing_decisions SET judged = CASE WHEN judged = 'fail' THEN 'fail' ELSE ?1 END, \
             judged_by = CASE WHEN judged = 'fail' THEN judged_by ELSE ?3 END \
         WHERE run_id = ?2 AND kind = 'subagent' AND task_kind = 'implement' \
           AND rowid < (SELECT rowid FROM routing_decisions WHERE id = ?3) \
           AND rowid > (SELECT COALESCE(MAX(rowid), 0) FROM routing_decisions \
                        WHERE run_id = ?2 AND verdict IS NOT NULL AND task_kind IN ('review', 'test') \
                          AND rowid < (SELECT MAX(rowid) FROM routing_decisions \
                                       WHERE run_id = ?2 AND kind = 'subagent' AND task_kind = 'implement' \
                                         AND rowid < (SELECT rowid FROM routing_decisions WHERE id = ?3)))",
    )
    .bind(verdict.as_str())
    .bind(run_id)
    .bind(row_id)
    .execute(db)
    .await?;
    Ok(())
}

/// The nearest earlier sub-agent row of `task_kind` in the run, before the
/// rework call's own row, was sent back; the rework's row links to it.
pub async fn mark_rework(db: &Db, run_id: &str, task_kind: &str, new_row_id: &str) -> Result<(), sqlx::Error> {
    let target: Option<String> = sqlx::query_scalar(
        "SELECT id FROM routing_decisions \
         WHERE run_id = ?1 AND kind = 'subagent' AND task_kind = ?2 \
           AND rowid < (SELECT rowid FROM routing_decisions WHERE id = ?3) \
         ORDER BY rowid DESC LIMIT 1",
    )
    .bind(run_id)
    .bind(task_kind)
    .bind(new_row_id)
    .fetch_optional(db)
    .await?;
    let Some(target) = target else { return Ok(()) };
    sqlx::query("UPDATE routing_decisions SET reworked = 1 WHERE id = ?").bind(&target).execute(db).await?;
    sqlx::query("UPDATE routing_decisions SET rework_of = ? WHERE id = ?")
        .bind(&target)
        .bind(new_row_id)
        .execute(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::routing::record::{parse, Event, Recorder};
    use crate::runs::routing::report::{outcome, DecisionRow, Outcome, ROW_COLUMNS};
    use serde_json::json;

    #[test]
    fn the_last_verdict_line_decides() {
        for (text, want) in [
            ("Looks fine.\nVerdict: PASS", Some(Verdict::Pass)),
            ("Two bugs.\nVerdict: FAIL — auth test red", Some(Verdict::Fail)),
            ("**Verdict:** FAIL", Some(Verdict::Fail)),
            ("**Verdict: PASS**", Some(Verdict::Pass)),
            ("  Verdict: pass", Some(Verdict::Pass)),
            ("Verdict: FAIL\nfixed on a second look\nVerdict: PASS", Some(Verdict::Pass)),
            ("Verdict: PASS\n\nagentId: a1 (use it to resume)", Some(Verdict::Pass)),
            ("Verdict: NONE — nothing to check", None),
            ("Verdict: PASS\nVerdict: none", None),
            ("All good, ship it.", None),
            ("Verdict: PASSED", None),
            ("verdict: PASS", None),
            ("", None),
        ] {
            assert_eq!(parse_verdict(text), want, "{text}");
        }
    }

    #[test]
    fn a_reply_in_text_blocks_is_read_whole() {
        let blocks = json!({"type": "tool_result", "content": [
            {"type": "text", "text": "Checked the diff.\nVerdict: FAIL"},
            {"type": "text", "text": "agentId: a1\n<usage>total_tokens: 10</usage>"}
        ]});
        assert_eq!(verdict_of(&blocks), Some(Verdict::Fail));
        assert_eq!(verdict_of(&json!({"content": "Verdict: PASS"})), Some(Verdict::Pass));
        assert_eq!(verdict_of(&json!({"content": [{"type": "image", "text": "Verdict: PASS"}]})), None);
        assert_eq!(verdict_of(&json!({})), None);
    }

    #[test]
    fn a_rework_starts_with_its_kind() {
        for yes in ["[implement] rework: fix x", "  [ review ]  REWORK : again", "[test]rework:x", "[docs] Rework: typo"] {
            assert!(is_rework(yes), "{yes}");
        }
        for no in ["[implement] fix rework: x", "rework: fix x", "[implement] rework fix", "[implement] reworked: x", "[implement rework: x", "", "[review] re"] {
            assert!(!is_rework(no), "{no}");
        }
    }

    /// Only a completed foreground reply carries a verdict; an error result
    /// is a failed call, never a verdict.
    #[test]
    fn only_a_completed_reply_gives_a_verdict() {
        let user = |block: Value, result: Value| json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": [block]}, "tool_use_result": result});
        let reply = json!({"type": "tool_result", "tool_use_id": "r", "content": "Verdict: FAIL"});
        let verdict = |events: Vec<Event>| match events.as_slice() {
            [Event::Result { verdict, .. }] => *verdict,
            other => panic!("{other:?}"),
        };
        assert_eq!(verdict(parse(&user(reply.clone(), json!({"status": "completed"})))), Some(Verdict::Fail));
        assert_eq!(verdict(parse(&user(reply, json!({"status": "async_launched"})))), None);
        let error = json!({"type": "tool_result", "tool_use_id": "r", "is_error": true, "content": "Verdict: FAIL"});
        assert_eq!(parse(&user(error, json!({"status": "completed"}))), vec![Event::Failed { tool_use_id: "r".into() }]);
    }

    // ---- through the recorder -----------------------------------------

    async fn recorder_db() -> Db {
        let db = crate::commands::response_styles::tests::test_db().await;
        sqlx::query("INSERT INTO runs (id, project_id, type, engine, created_at, routing_policy_version) VALUES ('r1', 'p1', 'session', 'claude', 'c', 1)")
            .execute(&db)
            .await
            .unwrap();
        db
    }

    fn call(id: &str, description: &str) -> Value {
        json!({"type": "assistant", "parent_tool_use_id": null, "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": id, "name": "Agent", "input": {"description": description, "model": "opus", "effort": "medium"}}
        ]}})
    }

    fn done(id: &str, reply: &str) -> Value {
        json!({"type": "user", "parent_tool_use_id": null,
            "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": [{"type": "text", "text": reply}]}]},
            "tool_use_result": {"status": "completed", "resolvedModel": "claude-opus-5-5"}})
    }

    /// (description, verdict, judged, reworked, outcome) in insertion order.
    async fn load(db: &Db) -> Vec<(String, Option<String>, Option<String>, i64, Outcome)> {
        let read: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT description, verdict FROM routing_decisions ORDER BY rowid").fetch_all(db).await.unwrap();
        let rows: Vec<DecisionRow> =
            sqlx::query_as(&format!("SELECT {ROW_COLUMNS} FROM routing_decisions ORDER BY rowid")).fetch_all(db).await.unwrap();
        read.into_iter()
            .zip(rows)
            .map(|((description, verdict), row)| (description, verdict, row.judged.clone(), row.reworked, outcome(&row)))
            .collect()
    }

    async fn feed(recorder: &mut Recorder, lines: &[Value]) {
        for line in lines {
            recorder.observe(Some(line)).await;
        }
    }

    fn judged_of(rows: &[(String, Option<String>, Option<String>, i64, Outcome)]) -> Vec<(&str, Option<&str>)> {
        rows.iter().map(|r| (r.0.as_str(), r.2.as_deref())).collect()
    }

    /// QO-AC77: a check's FAIL fails the `implement` work before it; PASS
    /// confirms it (an objective success).
    #[tokio::test]
    async fn a_checks_verdict_judges_the_implement_work_before_it() {
        for (reply, verdict, want) in [
            ("Two bugs in auth.\nVerdict: FAIL", "fail", Outcome::Failure),
            ("All good.\nVerdict: PASS", "pass", Outcome::Success { objective: true }),
        ] {
            let db = recorder_db().await;
            let mut recorder = Recorder::new(&db, "r1", "claude");
            feed(&mut recorder, &[call("a", "[implement] A"), call("b", "[implement] B"), done("a", "done"), done("b", "done")]).await;
            // Another run's work is never judged by this run's check.
            let mut other = Recorder::new(&db, "r2", "claude");
            other.observe(Some(&call("x", "[implement] X"))).await;
            feed(&mut recorder, &[call("d", "[docs] D"), call("r", "[review] R"), done("d", "written"), done("r", reply)]).await;

            let rows = load(&db).await;
            let judged = Some(verdict);
            assert_eq!(judged_of(&rows), vec![("[implement] A", judged), ("[implement] B", judged), ("[implement] X", None), ("[docs] D", None), ("[review] R", None)]);
            assert_eq!((rows[0].4, rows[1].4), (want, want));
            assert_eq!(rows[2].4, Outcome::NotCounted);
            assert_eq!(rows[4].1.as_deref(), Some(verdict), "the check keeps its own verdict");
            assert_eq!(rows[4].4, Outcome::NotCounted, "the check itself is not judged");
        }
    }

    /// A second check judges only the `implement` work made after the first
    /// verdict, also from a later drain.
    #[tokio::test]
    async fn a_second_check_judges_only_the_work_after_the_first() {
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), call("r", "[review] R"), done("r", "Verdict: FAIL")]).await;
        recorder.close().await;
        let mut next = Recorder::new(&db, "r1", "claude");
        feed(&mut next, &[call("c", "[implement] C"), call("t", "[test] T"), done("t", "Verdict: PASS")]).await;
        let rows = load(&db).await;
        assert_eq!(
            judged_of(&rows),
            vec![("[implement] A", Some("fail")), ("[review] R", None), ("[implement] C", Some("pass")), ("[test] T", None)]
        );
        // A check with no verdict line leaves the window open for the next one.
        let mut third = Recorder::new(&db, "r1", "claude");
        feed(&mut third, &[call("e", "[implement] E"), call("q", "[review] Q"), done("q", "Looks fine."), call("s", "[review] S"), done("s", "Verdict: FAIL")]).await;
        let rows = load(&db).await;
        assert_eq!(rows[4].2.as_deref(), Some("fail"), "E");
        assert_eq!(rows[2].2.as_deref(), Some("pass"), "C keeps the earlier verdict");
    }

    /// Two checks started together after the same work: the FAIL wins in
    /// either finish order.
    #[tokio::test]
    async fn parallel_checks_keep_a_fail_in_either_order() {
        for (first, second) in [(("t", "Verdict: FAIL"), ("r", "Verdict: PASS")), (("r", "Verdict: PASS"), ("t", "Verdict: FAIL"))] {
            let db = recorder_db().await;
            let mut recorder = Recorder::new(&db, "r1", "claude");
            feed(&mut recorder, &[call("a", "[implement] A"), done("a", "done"), call("r", "[review] R"), call("t", "[test] T")]).await;
            feed(&mut recorder, &[done(first.0, first.1), done(second.0, second.1)]).await;
            let rows = load(&db).await;
            assert_eq!(judged_of(&rows)[0], ("[implement] A", Some("fail")), "{first:?} then {second:?}");
            assert_eq!(rows[0].4, Outcome::Failure);
            assert_eq!((rows[1].1.as_deref(), rows[2].1.as_deref()), (Some("pass"), Some("fail")), "each check keeps its own verdict");
        }
        // Two PASSes confirm the work; a later check after new work judges only that work.
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), call("r", "[review] R"), call("t", "[test] T"), done("t", "Verdict: PASS"), done("r", "Verdict: PASS")]).await;
        feed(&mut recorder, &[call("b", "[implement] B"), call("s", "[review] S"), done("s", "Verdict: FAIL")]).await;
        let rows = load(&db).await;
        assert_eq!(judged_of(&rows)[0], ("[implement] A", Some("pass")));
        assert_eq!(judged_of(&rows)[3], ("[implement] B", Some("fail")));
    }

    /// QO-FR08-04: only a check gives a verdict. An `implement` (or `docs`)
    /// reply that ends with `Verdict: PASS` judges nothing and does not close
    /// the window of the next real check.
    #[tokio::test]
    async fn a_verdict_from_a_non_check_is_ignored() {
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), done("a", "done"), call("b", "[implement] B"), done("b", "Copied.\nVerdict: PASS")]).await;
        feed(&mut recorder, &[call("d", "[docs] D"), done("d", "Verdict: PASS")]).await;
        let rows = load(&db).await;
        assert!(rows.iter().all(|r| r.1.is_none() && r.2.is_none()), "{rows:?}");
        assert_eq!(rows[0].4, Outcome::NotCounted);
        feed(&mut recorder, &[call("r", "[review] R"), done("r", "Verdict: FAIL")]).await;
        let rows = load(&db).await;
        assert_eq!(judged_of(&rows)[..2], [("[implement] A", Some("fail")), ("[implement] B", Some("fail"))]);
    }

    /// QO-AC78: `[kind] rework:` sends back the nearest earlier work of that
    /// kind in the run, also one recorded by an earlier drain.
    #[tokio::test]
    async fn a_rework_sends_back_the_nearest_earlier_work_of_its_kind() {
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), done("a", "done"), call("a2", "[implement] rework: fix x")]).await;
        let rows = load(&db).await;
        assert_eq!((rows[0].3, rows[0].4), (1, Outcome::Failure));
        assert_eq!((rows[1].3, rows[1].4), (0, Outcome::NotCounted), "the rework itself is new work");

        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("x", "[review] X"), call("y", "[review] Y"), call("i", "[implement] I")]).await;
        recorder.close().await;
        let mut next = Recorder::new(&db, "r1", "claude");
        next.observe(Some(&call("z", "[review] rework: check again"))).await;
        let reworked: Vec<(String, i64)> = load(&db).await.into_iter().map(|r| (r.0, r.3)).collect();
        let want = [("[review] X", 0), ("[review] Y", 1), ("[implement] I", 0), ("[review] rework: check again", 0)];
        assert_eq!(reworked, want.map(|(d, r)| (d.to_string(), r)));
    }

    /// (id, rework_of, judged_by) in insertion order.
    async fn links(db: &Db) -> Vec<(String, Option<String>, Option<String>)> {
        sqlx::query_as("SELECT id, rework_of, judged_by FROM routing_decisions ORDER BY rowid").fetch_all(db).await.unwrap()
    }

    /// QO-AC89: a rework's row links to the work it redoes; the judged work
    /// keeps the id of the check that failed it, also after a later PASS.
    #[tokio::test]
    async fn a_rework_and_a_verdict_link_their_rows() {
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), done("a", "done"), call("a2", "[implement] rework: fix x")]).await;
        let rows = links(&db).await;
        assert_eq!((rows[0].1.as_deref(), rows[1].1.as_deref()), (None, Some(rows[0].0.as_str())));
        // No earlier work of that kind: nothing to link.
        recorder.observe(Some(&call("d", "[docs] rework: typo"))).await;
        assert_eq!(links(&db).await[2].1, None);

        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), done("a", "done"), call("r", "[review] R"), call("t", "[test] T")]).await;
        feed(&mut recorder, &[done("r", "Verdict: FAIL"), done("t", "Verdict: PASS")]).await;
        let rows = links(&db).await;
        assert_eq!(rows[0].2.as_deref(), Some(rows[1].0.as_str()), "the FAIL's check");
        assert_eq!((rows[1].2.as_deref(), rows[2].2.as_deref()), (None, None), "a check is not judged");
        // A PASS alone names its own check.
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        feed(&mut recorder, &[call("a", "[implement] A"), call("t", "[test] T"), done("t", "Verdict: PASS")]).await;
        let rows = links(&db).await;
        assert_eq!(rows[0].2.as_deref(), Some(rows[1].0.as_str()));
    }

    /// QO-AC90: the same work asked again one tier up links to the call it
    /// escalates; a plain first call links to nothing.
    #[tokio::test]
    async fn an_escalated_sub_agent_links_to_the_earlier_call() {
        let db = recorder_db().await;
        let mut recorder = Recorder::new(&db, "r1", "claude");
        let call = |id: &str, model: &str| {
            json!({"type": "assistant", "parent_tool_use_id": null, "message": {"role": "assistant", "content": [
                {"type": "tool_use", "id": id, "name": "Agent", "input": {"description": "[review] check auth", "model": model, "effort": "medium"}}
            ]}})
        };
        feed(&mut recorder, &[call("a", "sonnet"), call("b", "opus")]).await;
        let rows = links(&db).await;
        assert_eq!((rows[0].1.as_deref(), rows[1].1.as_deref()), (None, Some(rows[0].0.as_str())));
    }
}
