use super::super::tests::test_db;
use super::super::{FORMAT, VERSION};
use super::*;
use crate::data_root::test_support::TempTree;

const GOOD: &str = "4b0c2a1e-6f3d-4c8b-9a7e-1d2f3a4b5c6d";

/// Ids a hand-edited backup could carry, including shapes that are paths only on Windows.
const BAD_IDS: &[&str] = &[
    "../../x",
    "a/b",
    "c1",
    "4b0c2a1e6f3d4c8b9a7e1d2f3a4b5c6d",
    "..\\..\\x",
    "C:\\x",
    "\\\\?\\C:\\x",
];

fn names(dir: &Path) -> Vec<String> {
    let mut out: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    out.sort();
    out
}

async fn row(db: &Db, cli: Cli, label: &str) -> (String, String) {
    sqlx::query_as(&format!("SELECT id, {} FROM {} WHERE label = ?", cli.dir_column(), cli.table()))
        .bind(label)
        .fetch_one(db)
        .await
        .unwrap()
}

async fn insert(db: &Db, cli: Cli, id: &str, label: &str, status: &str) {
    sqlx::query(&format!(
        "INSERT INTO {} (id, label, {}, status, is_default, created_at) VALUES (?, ?, ?, ?, 0, 'now')",
        cli.table(),
        cli.dir_column()
    ))
    .bind(id)
    .bind(label)
    .bind(format!("/dir/{id}"))
    .bind(status)
    .execute(db)
    .await
    .unwrap();
}

async fn insert_azure(db: &Db, data_root: &Path, id: &str, label: &str) -> PathBuf {
    sqlx::query("INSERT INTO azure_accounts (id, label, created_at) VALUES (?, ?, 'now')")
        .bind(id)
        .bind(label)
        .execute(db)
        .await
        .unwrap();
    let dir = crate::azure_sandbox::account_dir(data_root, id).unwrap();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn labels(claude: &[&str], codex: &[&str], azure: &[&str]) -> Labels {
    let own = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
    Labels { claude: own(claude), codex: own(codex), azure: own(azure) }
}

/// Azure sign-in needs its feature, which is off by default.
async fn azure_feature_on(db: &Db) {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('feature.infra_access.azure', 'true')")
        .execute(db)
        .await
        .unwrap();
}

/// [`needs_sign_in`] that expects no warning.
async fn listed(db: &Db, labels: &Labels, data_root: &Path) -> Vec<AccountToSignIn> {
    let mut warnings = Vec::new();
    let list = needs_sign_in(db, labels, data_root, &mut warnings).await;
    assert!(warnings.is_empty(), "{warnings:?}");
    list
}

fn entry(kind: &'static str, id: &str, label: &str) -> AccountToSignIn {
    AccountToSignIn { kind, id: id.to_string(), label: label.to_string() }
}

#[test]
fn only_a_canonical_uuid_is_kept_as_the_hint() {
    assert_eq!(uuid_or_empty(GOOD), GOOD);
    for bad in BAD_IDS
        .iter()
        .copied()
        .chain(["", "4B0C2A1E-6F3D-4C8B-9A7E-1D2F3A4B5C6D", "{4b0c2a1e-6f3d-4c8b-9a7e-1d2f3a4b5c6d}"])
        .chain(["urn:uuid:4b0c2a1e-6f3d-4c8b-9a7e-1d2f3a4b5c6d"])
    {
        assert_eq!(uuid_or_empty(bad), "", "{bad}");
    }
}

#[tokio::test]
async fn a_bad_or_taken_hint_gets_a_fresh_uuid() {
    let db = test_db().await;
    for cli in [Cli::Claude, Cli::Codex] {
        assert_eq!(free_account_id(&db, cli, GOOD).await, GOOD);
        for bad in BAD_IDS {
            let id = free_account_id(&db, cli, bad).await;
            assert!(Uuid::parse_str(&id).is_ok() && id != *bad, "{bad} -> {id}");
        }
    }
    insert(&db, Cli::Claude, GOOD, "Taken", "ready").await;
    let id = free_account_id(&db, Cli::Claude, GOOD).await;
    assert!(Uuid::parse_str(&id).is_ok() && id != GOOD);
}

#[test]
fn account_home_is_one_plain_name_under_the_root_on_every_os() {
    let tree = TempTree::new("dv23-home");
    let root = tree.path().join("claude-accounts");
    let home = account_home(&root, GOOD).unwrap();
    assert_eq!(home, root.join(GOOD));
    assert_eq!(home.parent(), Some(root.as_path()));
    let refused = [
        "", ".", "..", "../../x", "a/b", "..\\..\\x", "a\\b", "C:\\x", "C:x", "\\\\?\\C:\\x",
        "\\\\server\\share", "/abs", "a:b", "x\0",
    ];
    for id in refused {
        assert!(account_home(&root, id).is_err(), "{id:?}");
        assert!(!single_name(id), "{id:?}");
    }
}

#[tokio::test]
async fn a_bad_id_imports_under_a_fresh_uuid_inside_the_accounts_root() {
    let tree = TempTree::new("dv23-import");
    let data = tree.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    for (cli, dir) in [(Cli::Claude, "claude-accounts"), (Cli::Codex, "codex-accounts")] {
        let db = test_db().await;
        let root = data.join(dir);
        let mut ids = Vec::new();
        for (i, bad) in BAD_IDS.iter().enumerate() {
            let label = format!("acc {i}");
            let result = import_cli_account(&db, cli, &root, bad, &label).await;
            assert_eq!(result, Ok(Upsert::Created), "{bad}");
            let (id, home) = row(&db, cli, &label).await;
            assert!(id != *bad && uuid_or_empty(&id) == id, "{bad} -> {id}");
            assert_eq!(Path::new(&home), root.join(&id));
            ids.push(id);
        }
        ids.sort();
        // Nothing outside the root: `../../x` would land in `tree`, `C:\x` in `root`.
        assert_eq!(names(&root), ids);
    }
    assert_eq!(names(tree.path()), ["data"]);
    assert_eq!(names(&data), ["claude-accounts", "codex-accounts"]);
}

#[tokio::test]
async fn a_free_canonical_id_is_kept_and_an_existing_label_is_left_alone() {
    let tree = TempTree::new("dv23-keep");
    for cli in [Cli::Claude, Cli::Codex] {
        let db = test_db().await;
        let root = tree.path().join(cli.kind());
        assert_eq!(import_cli_account(&db, cli, &root, GOOD, "Work").await, Ok(Upsert::Created));
        let (id, home) = row(&db, cli, "Work").await;
        assert_eq!(id, GOOD);
        assert_eq!(Path::new(&home), root.join(GOOD));
        assert!(root.join(GOOD).is_dir());

        let other = "9f8e7d6c-5b4a-4321-8fed-cba987654321";
        assert_eq!(import_cli_account(&db, cli, &root, other, "Work").await, Ok(Upsert::Unchanged));
        assert_eq!(names(&root), [GOOD]);
    }
}

#[tokio::test]
async fn every_kind_not_signed_in_is_listed_in_order() {
    let tree = TempTree::new("dv23-list");
    let db = test_db().await;
    insert(&db, Cli::Claude, "c-1", "Claude work", "unknown").await;
    insert(&db, Cli::Codex, "x-1", "Codex work", "unknown").await;
    insert_azure(&db, tree.path(), "a-1", "Azure dev").await;
    azure_feature_on(&db).await;
    let list = listed(&db, &labels(&["Claude work"], &["Codex work"], &["Azure dev"]), tree.path()).await;
    assert_eq!(
        list,
        [entry("claude", "c-1", "Claude work"), entry("codex", "x-1", "Codex work"), entry("azure", "a-1", "Azure dev")]
    );
}

#[tokio::test]
async fn signed_in_unknown_and_duplicate_accounts_are_not_listed_twice() {
    let tree = TempTree::new("dv23-skip");
    let db = test_db().await;
    insert(&db, Cli::Claude, "c-ready", "Ready", "ready").await;
    insert(&db, Cli::Codex, "x-1", "Codex work", "needs_login").await;
    let signed = insert_azure(&db, tree.path(), "a-in", "Signed").await;
    std::fs::write(signed.join("azureProfile.json"), r#"{"subscriptions":[{"id":"s1"}]}"#).unwrap();
    insert_azure(&db, tree.path(), "a-dev", "dev").await;
    let backup = labels(&["Ready", "Missing"], &["Codex work", "Codex work"], &["Signed", "  Dev ", "", "dev"]);
    azure_feature_on(&db).await;
    let list = listed(&db, &backup, tree.path()).await;
    // The row shows the local label, as Settings does, not the backup's "Dev".
    assert_eq!(list, [entry("codex", "x-1", "Codex work"), entry("azure", "a-dev", "dev")]);
}

#[tokio::test]
async fn azure_is_not_listed_while_its_feature_is_off() {
    let tree = TempTree::new("dv23-azure-off");
    let db = test_db().await;
    insert(&db, Cli::Claude, "c-1", "Claude work", "unknown").await;
    insert_azure(&db, tree.path(), "a-1", "Azure dev").await;
    let list = listed(&db, &labels(&["Claude work"], &[], &["Azure dev"]), tree.path()).await;
    assert_eq!(list, [entry("claude", "c-1", "Claude work")]);
}

#[tokio::test]
async fn a_failed_lookup_is_reported_as_a_warning() {
    // No migrations: every lookup fails.
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    let mut warnings = Vec::new();
    let list = needs_sign_in(&db, &labels(&["Work"], &[], &[]), Path::new("/none"), &mut warnings).await;
    assert!(list.is_empty());
    assert_eq!(warnings.len(), 1);
    assert!(warnings[0].starts_with("Accounts to sign in: claude 'Work': "), "{}", warnings[0]);
}

#[test]
fn labels_are_read_from_each_account_list_of_the_bundle() {
    let bundle: Bundle = serde_json::from_value(serde_json::json!({
        "format": FORMAT,
        "version": VERSION,
        "exported_at": "now",
        "claude_accounts": [{ "id": "c", "label": "C" }],
        "codex_accounts": [{ "id": "x", "label": "X" }],
        "azure_accounts": [{ "id": "a", "label": "A" }],
    }))
    .unwrap();
    let l = Labels::of(&bundle);
    assert_eq!((l.claude, l.codex, l.azure), (vec!["C".to_string()], vec!["X".to_string()], vec!["A".to_string()]));
}
