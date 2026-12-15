//! QO-FR08-01: the one policy version the app itself makes (`source = 'app'`).
//! A stored version is never edited (a resume reads its bytes back,
//! [`super::policy`]), so the new floors and rules 5–6 arrive as a new version
//! built from the current table, once, at startup.
//!
//! "Once" = a `source = 'app'` row exists, not "the table still has the old
//! floors": the content rule would undo a later "Go back to this version" at
//! every startup.

use super::policy::KindRule;
use super::tier::{Effort, Model, Tier};
use super::update::{self, Change};
use crate::db::Db;

/// The kinds whose work must not drop below Opus (QO-FR08-01). Accepted cost:
/// they can no longer step down on their own.
const FLOOR_KINDS: [&str; 3] = ["implement", "review", "plan"];

fn app_floor() -> Tier {
    Tier::new(Model::Opus, Effort::Medium)
}

/// Pure: `table` with the app floor on [`FLOOR_KINDS`] and their tier raised
/// to it when below, and one change per kind that moved. A floor or tier
/// already at or above it stays; a kind with no tier keeps none.
pub fn with_app_floor(table: &[KindRule]) -> (Vec<KindRule>, Vec<Change>) {
    let floor = app_floor();
    let raise = |t: Option<Tier>| t.map(|t| if update::at_or_above(t, Some(floor)) { t } else { floor });
    let mut changes = Vec::new();
    let table = table
        .iter()
        .map(|rule| {
            if !FLOOR_KINDS.contains(&rule.kind.as_str()) {
                return rule.clone();
            }
            let next = KindRule { kind: rule.kind.clone(), tier: raise(rule.tier), floor: raise(rule.floor).or(Some(floor)) };
            if next != *rule {
                changes.push(Change { kind: rule.kind.clone(), from: rule.tier, to: next.tier, basis: None, floor: next.floor });
            }
            next
        })
        .collect();
    (table, changes)
}

/// Make the app version when none exists yet; returns the version made. The
/// user hears of it like an automatic update (the pending notice).
pub async fn ensure_app_version(db: &Db) -> Result<Option<i64>, String> {
    let _one_at_a_time = update::LOCK.lock().await;
    let made: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM routing_policies WHERE source = 'app')")
        .fetch_one(db)
        .await
        .map_err(|e| e.to_string())?;
    if made {
        return Ok(None);
    }
    let (_, current) = update::current_table(db).await?;
    let (table, changes) = with_app_floor(&current);
    // Made even with no floor to move: the version brings rules 5–6.
    let version = update::create_version(db, "app", &table, &changes).await?;
    crate::commands::settings::set_setting(db, update::NOTICE_SETTING, &version.to_string()).await?;
    Ok(Some(version))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::routing::policy::{self, v1_table};
    use Effort::*;
    use Model::*;

    async fn db() -> Db {
        let db = policy::tests::db().await;
        policy::ensure_seeded(&db).await.unwrap();
        db
    }

    async fn versions(db: &Db) -> Vec<(i64, String)> {
        sqlx::query_as("SELECT version, source FROM routing_policies ORDER BY version").fetch_all(db).await.unwrap()
    }

    async fn table_of(db: &Db, version: i64) -> Vec<KindRule> {
        let json: String =
            sqlx::query_scalar("SELECT table_json FROM routing_policies WHERE version = ?").bind(version).fetch_one(db).await.unwrap();
        serde_json::from_str(&json).unwrap()
    }

    fn rule<'a>(table: &'a [KindRule], kind: &str) -> &'a KindRule {
        table.iter().find(|r| r.kind == kind).unwrap()
    }

    /// QO-AC74: from the seeded version 1, one `app` version with the new
    /// floors, a notice, and nothing more on a second startup.
    #[tokio::test]
    async fn the_app_version_raises_the_floors_once() {
        let db = db().await;
        assert_eq!(ensure_app_version(&db).await.unwrap(), Some(2));
        assert_eq!(versions(&db).await, vec![(1, "default".into()), (2, "app".into())]);
        let v1 = v1_table();
        let v2 = table_of(&db, 2).await;
        for kind in FLOOR_KINDS {
            assert_eq!(rule(&v2, kind).floor, Some(Tier::new(Opus, Medium)), "{kind}");
            assert_eq!(rule(&v2, kind).tier, rule(&v1, kind).tier, "{kind} was on opus/medium already");
        }
        for kind in ["search", "docs", "test", "other"] {
            assert_eq!(rule(&v2, kind), rule(&v1, kind), "{kind} unchanged");
        }
        let text = policy::text_of(&db, 2).await.unwrap();
        assert!(text.contains("implement, review, plan: opus / medium"), "{text}");
        assert!(text.contains("Verdict: PASS"));
        assert_eq!(policy::current(&db).await.map(|(v, _)| v), Some(2), "new sessions bind to it");

        let notice = update::take_notice(&db).await.unwrap().unwrap();
        assert_eq!(notice.version, 2);
        let floor = Some(Tier::new(Opus, Medium));
        let tier = Some(Tier::new(Opus, Medium));
        assert_eq!(
            notice.changes,
            FLOOR_KINDS.map(|kind| Change { kind: kind.into(), from: tier, to: tier, basis: None, floor }).to_vec()
        );

        // A second startup.
        assert_eq!(ensure_app_version(&db).await.unwrap(), None);
        assert_eq!(versions(&db).await.len(), 2);
        assert_eq!(update::take_notice(&db).await.unwrap(), None);
    }

    /// A kind stepped below the new floor is raised to it; a revert after the
    /// app version is kept at the next startup.
    #[tokio::test]
    async fn a_tier_below_the_floor_is_raised_and_a_revert_is_kept() {
        let db = db().await;
        let mut lowered = v1_table();
        lowered.iter_mut().find(|r| r.kind == "implement").unwrap().tier = Some(Tier::new(Sonnet, Low));
        lowered.iter_mut().find(|r| r.kind == "review").unwrap().tier = Some(Tier::new(Opus, High));
        sqlx::query("INSERT INTO routing_policies (version, created_at, source, table_json, text) VALUES (2, 'c', 'auto', ?, 'V2')")
            .bind(serde_json::to_string(&lowered).unwrap())
            .execute(&db)
            .await
            .unwrap();

        assert_eq!(ensure_app_version(&db).await.unwrap(), Some(3));
        let v3 = table_of(&db, 3).await;
        assert_eq!(rule(&v3, "implement").tier, Some(Tier::new(Opus, Medium)), "raised");
        assert_eq!(rule(&v3, "review").tier, Some(Tier::new(Opus, High)), "above the floor: kept");
        let text = policy::text_of(&db, 3).await.unwrap();
        assert!(text.contains("- implement: opus / medium\n") && text.contains("- review: opus / high\n"), "{text}");

        update::revert(&db, 1).await.unwrap();
        assert_eq!(ensure_app_version(&db).await.unwrap(), None, "the user went back: no new app version");
        assert_eq!(versions(&db).await.last(), Some(&(4, "revert".to_string())));
    }

    #[test]
    fn floors_already_high_enough_stay_and_a_kind_with_no_tier_keeps_none() {
        let mut table = v1_table();
        for rule in table.iter_mut().filter(|r| r.kind == "plan") {
            rule.floor = Some(Tier::new(Opus, High));
            rule.tier = Some(Tier::new(Opus, High));
        }
        for rule in table.iter_mut().filter(|r| r.kind == "review") {
            rule.tier = None;
            rule.floor = None;
        }
        let (next, changes) = with_app_floor(&table);
        assert_eq!(rule(&next, "plan"), rule(&table, "plan"));
        assert_eq!(rule(&next, "review").tier, None);
        assert_eq!(rule(&next, "review").floor, Some(Tier::new(Opus, Medium)));
        assert_eq!(changes.iter().map(|c| c.kind.as_str()).collect::<Vec<_>>(), vec!["implement", "review"]);
        // Old `changes_json` (no `floor`) still reads, and a move with none writes none.
        let old: Change = serde_json::from_str(r#"{"kind":"docs","from":null,"to":null,"basis":null}"#).unwrap();
        assert_eq!(old.floor, None);
        assert!(!serde_json::to_string(&old).unwrap().contains("floor"));
    }
}
