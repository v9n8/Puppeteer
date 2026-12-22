use super::super::tests::test_db;
use super::super::{Bundle, FORMAT, VERSION};
use super::*;
use crate::data_root::test_support::TempTree;
use serde_json::{json, Value};
use std::fs;

const CONFIG: &str = "[profile dev]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\n\
aws_access_key_id = AKIAPROFILEKEY\n\
[sso-session corp]\nsso_start_url = https://corp.awsapps.com/start\nsso_region = us-east-1\n\
[profile keys]\nrole_arn = arn:aws:iam::1:role/y\n";

fn account(label: &str, profile: Option<&str>) -> Value {
    json!({ "id": label, "label": label, "auth_method": "profile", "region": "us-east-1", "profile_name": profile })
}

fn bundle(extra: Value) -> Bundle {
    let mut v = json!({ "format": FORMAT, "version": VERSION, "exported_at": "now" });
    v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    serde_json::from_value(v).unwrap()
}

fn profile(name: &str, role: &str) -> Value {
    json!({
        "name": name,
        "settings": { "sso_session": "corp", "sso_account_id": "111122223333", "sso_role_name": role },
        "sso_session": { "name": "corp", "settings": { "sso_start_url": "https://corp.awsapps.com/start", "sso_region": "us-east-1" } },
    })
}

/// A fake home with a backup file holding `profiles`; returns it, the bundle path and the config path.
fn setup(profiles: Value) -> (TempTree, String, PathBuf) {
    let tree = TempTree::new("aws-profiles-cmd");
    fs::create_dir_all(tree.path()).unwrap();
    let file = tree.path().join("b.puppeteer-backup");
    let v = json!({ "format": FORMAT, "version": VERSION, "exported_at": "now", "aws_profiles": profiles });
    fs::write(&file, serde_json::to_vec(&v).unwrap()).unwrap();
    let config = tree.path().join(".aws").join("config");
    (tree, file.display().to_string(), config)
}

async fn aws_on(db: &Db) {
    sqlx::query("INSERT OR REPLACE INTO settings (key, value) VALUES ('feature.infra_access.aws', 'true')")
        .execute(db)
        .await
        .unwrap();
}

#[test]
fn old_bundle_without_aws_profiles_reads() {
    assert!(bundle(json!({ "aws_accounts": [account("a", Some("dev"))] })).aws_profiles.is_empty());
}

#[test]
fn bundle_round_trips_aws_profiles() {
    let b = bundle(json!({ "aws_profiles": [profile("dev", "Admin")] }));
    let again: Bundle = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
    assert_eq!(again.aws_profiles, b.aws_profiles);
    assert_eq!(again.aws_profiles[0].sso_session.as_ref().unwrap().name, "corp");
}

#[test]
fn defs_skip_accounts_without_profile() {
    let tree = TempTree::new("aws-profiles-defs");
    fs::create_dir_all(tree.path()).unwrap();
    let config = tree.path().join("config");
    fs::write(&config, CONFIG).unwrap();
    let accounts: Vec<AwsEntry> = serde_json::from_value(json!([
        account("a", Some(" dev ")),
        account("b", None),
        account("c", Some("  ")),
        account("d", Some("dev")),
        account("e", Some("keys")),
    ]))
    .unwrap();
    let defs = defs_from(&accounts, &config);
    assert_eq!(defs.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["dev"]);
    let json = serde_json::to_string(&defs).unwrap();
    assert!(!json.contains("AKIA") && !json.contains("aws_access_key_id") && !json.contains("role_arn"), "{json}");
    assert!(defs_from(&accounts, &tree.path().join("missing")).is_empty());
}

#[tokio::test]
async fn disabled_aws_feature_refuses_preview_and_apply() {
    let db = test_db().await;
    let (_tree, bundle_path, config) = setup(json!([profile("dev", "Admin")]));
    assert!(preview_in(&db, &bundle_path, Some(&config)).await.is_err());
    assert!(apply_in(&db, &bundle_path, Some(config.clone()), vec!["dev".into()], Io::system()).await.is_err());
    assert!(!config.exists(), "nothing written");
    assert!(!config.parent().unwrap().exists());
}

#[tokio::test]
async fn preview_writes_nothing_and_leaks_no_value() {
    let db = test_db().await;
    aws_on(&db).await;
    let (_tree, bundle_path, config) = setup(json!([profile("dev", "Admin"), profile("new", "ReadOnly")]));
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let local = "[profile dev]\nsso_session = corp\nsso_account_id = 111122223333\nsso_role_name = Admin\n\
                 [sso-session corp]\nsso_start_url = https://corp.awsapps.com/start\nsso_region = us-east-1\n";
    fs::write(&config, local).unwrap();
    let before = fs::metadata(&config).unwrap().modified().unwrap();
    let preview = preview_in(&db, &bundle_path, Some(&config)).await.unwrap();
    assert_eq!(fs::read_to_string(&config).unwrap(), local);
    assert_eq!(fs::metadata(&config).unwrap().modified().unwrap(), before);
    assert_eq!(fs::read_dir(config.parent().unwrap()).unwrap().count(), 1);
    let json = serde_json::to_value(&preview).unwrap();
    assert_eq!(
        json,
        json!({ "rows": [
            { "name": "dev", "state": "exists", "startUrl": "https://corp.awsapps.com/start", "ssoSession": "corp" },
            { "name": "new", "state": "willAdd", "startUrl": "https://corp.awsapps.com/start", "ssoSession": "corp" },
        ] })
    );
}

#[tokio::test]
async fn apply_returns_added_with_start_url() {
    let db = test_db().await;
    aws_on(&db).await;
    let (_tree, bundle_path, config) = setup(json!([profile("a", "Admin"), profile("b", "ReadOnly")]));
    let result = apply_in(&db, &bundle_path, Some(config.clone()), vec!["a".into()], Io::system()).await.unwrap();
    assert_eq!(
        serde_json::to_value(&result).unwrap(),
        json!({ "added": [{ "name": "a", "startUrl": "https://corp.awsapps.com/start" }] })
    );
    let text = fs::read_to_string(&config).unwrap();
    assert!(text.contains("[profile a]") && !text.contains("[profile b]"));
    let again = apply_in(&db, &bundle_path, Some(config.clone()), vec!["a".into(), "b".into()], Io::system()).await.unwrap();
    assert_eq!(again.added.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["b"]);
    assert!(again.backup_path.is_some_and(|p| p.contains("config.puppeteer-backup-")));
}

#[tokio::test]
async fn apply_failure_is_an_answer_not_an_error() {
    let db = test_db().await;
    aws_on(&db).await;
    let (_tree, bundle_path, config) = setup(json!([profile("a", "Admin")]));
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, [0xffu8, 0xfe]).unwrap();
    let result = apply_in(&db, &bundle_path, Some(config.clone()), vec!["a".into()], Io::system()).await.unwrap();
    let failure = result.failure.unwrap();
    assert_eq!(failure.code, "not_utf8");
    assert!(result.added.is_empty());
    assert_eq!(fs::read(&config).unwrap(), [0xffu8, 0xfe]);
}

#[tokio::test]
async fn preview_and_apply_report_codes_the_ui_translates() {
    let db = test_db().await;
    aws_on(&db).await;
    let (_tree, bundle_path, config) = setup(json!([profile("a", "Admin")]));
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(&config, [0xffu8, 0xfe]).unwrap();
    let preview = serde_json::to_value(preview_in(&db, &bundle_path, Some(&config)).await.unwrap()).unwrap();
    assert_eq!(preview["rows"], json!([]));
    assert_eq!(preview["failure"]["code"], "read_not_utf8", "a read, never worded as a write");
    let preview = serde_json::to_value(preview_in(&db, &bundle_path, None).await.unwrap()).unwrap();
    assert_eq!(preview["failure"]["code"], "no_home");
    let apply = apply_in(&db, &bundle_path, None, vec!["a".into()], Io::system()).await.unwrap();
    assert_eq!(apply.failure.unwrap().code, "no_home");
}
