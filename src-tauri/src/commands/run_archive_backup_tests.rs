//! The archived sessions' place in the backup file (CA-08). Declared as a child of
//! `settings_backup.rs` so it can read the private `Bundle`; the round trip itself
//! is tested in `run_archive_backup.rs`.

use super::Bundle;

const HEAD: &str = r#""format": "puppeteer-settings-backup", "version": 1, "exported_at": "t""#;

#[test]
fn a_backup_from_before_the_archive_reads_as_none_archived() {
    let old: Bundle = serde_json::from_str(&format!("{{{HEAD}}}")).unwrap();
    assert!(old.archived_runs.is_empty());
    assert_eq!(old.info().counts["archivedSessions"], 0);
}

#[test]
fn archived_sessions_are_counted_in_the_backup_contents() {
    let json = format!(
        r#"{{{HEAD}, "archived_runs": [
            {{"run_id": "r1", "session_id": "s1", "archived_at": "t1"}},
            {{"run_id": "r2", "archived_at": "t2"}}
        ]}}"#
    );
    let bundle: Bundle = serde_json::from_str(&json).unwrap();
    assert_eq!(bundle.archived_runs[1].session_id, None);
    assert_eq!(bundle.info().counts["archivedSessions"], 2);
}
