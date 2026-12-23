//! Side chats stay on the computer: the phone cannot list or open one, so it
//! gets none of its frames (prompt, answer, end, attention, meta) and cannot
//! answer its prompts. A push only counts a side chat's open prompts as
//! "answer on the computer".

use crate::db::Db;
use crate::runs::permission::PendingPermission;

/// Whether `run_id` is a side chat. A failed lookup (logged in `lookup`) reads
/// as "yes": the phone fails closed. Its lists fail on such an error anyway, so
/// a dropped frame or a refused answer costs nothing the user would miss.
pub async fn is_side_chat(db: &Db, run_id: &str) -> bool {
    match crate::runs::side_of::lookup(db, run_id).await {
        Ok(main) => main.is_some(),
        Err(_) => true,
    }
}

/// The open prompts the phone may see and answer: none of a side chat's.
pub fn for_phone(all: Vec<PendingPermission>) -> impl Iterator<Item = PendingPermission> {
    all.into_iter().filter(|p| p.event.side_of_run_id.is_none())
}

/// Open prompt counts for a push: (answerable on the phone, side chats' that
/// only the computer can answer).
pub fn open_prompt_counts(all: &[PendingPermission]) -> (u32, u32) {
    let desk = all.iter().filter(|p| p.event.side_of_run_id.is_some()).count();
    let phone = all.len() - desk;
    (u32::try_from(phone).unwrap_or(u32::MAX), u32::try_from(desk).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runs::permission::PermissionRequestEvent;

    fn prompt(run_id: &str, side_of: Option<&str>) -> PendingPermission {
        PendingPermission {
            event: PermissionRequestEvent {
                run_id: run_id.to_string(),
                request_id: format!("{run_id}-q"),
                side_of_run_id: side_of.map(str::to_string),
                ..Default::default()
            },
            requested_at: chrono::Utc::now(),
            generation: None,
        }
    }

    #[test]
    fn side_chat_prompts_count_as_desk_only() {
        let all = [prompt("a", None), prompt("side", Some("a")), prompt("b", None)];
        assert_eq!(open_prompt_counts(&all), (2, 1));
        assert_eq!(open_prompt_counts(&[]), (0, 0));
    }

    #[test]
    fn the_phone_never_gets_a_side_chat_prompt() {
        let ids: Vec<String> =
            for_phone(vec![prompt("a", None), prompt("side", Some("a"))]).map(|p| p.event.run_id).collect();
        assert_eq!(ids, vec!["a".to_string()]);
    }

    #[tokio::test]
    async fn is_side_chat_reads_the_run_row() {
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for sql in [
            "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')",
            "INSERT INTO runs (id, project_id, type, status, engine, created_at) VALUES ('main', 'p1', 'session', 'done', 'claude', 'c')",
            "INSERT INTO runs (id, project_id, type, status, engine, created_at, side_of_run_id)
             VALUES ('side', 'p1', 'session', 'running', 'claude', 'c', 'main')",
        ] {
            sqlx::query(sql).execute(&db).await.unwrap();
        }
        assert!(is_side_chat(&db, "side").await);
        assert!(!is_side_chat(&db, "main").await);
        assert!(!is_side_chat(&db, "gone").await);
    }

    #[tokio::test]
    async fn a_failed_lookup_keeps_the_run_off_the_phone() {
        // No migrations: the `runs` table is missing, so the lookup fails.
        let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
        assert!(is_side_chat(&db, "main").await);
    }
}
