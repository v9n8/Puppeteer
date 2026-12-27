//! Folders of Azure accounts with no `azure_accounts` row:
//! `<app data>/azure-accounts/<id>/`. A new account's row is written only once
//! its login succeeds (`create_azure_account`), so quitting the app mid-login
//! leaves the folder; a delete whose folder removal failed does too. The whole
//! folder goes (it holds only that sign-in's az token cache). A folder changed
//! within the last hour may be a login still running: kept.

use super::breakdown::{Window, FRESH};
use super::{fs_safe, Category, Ctx, Item, Target, CAT_AZURE_ORPHANS};
use std::collections::HashSet;
use std::path::Path;
use std::time::SystemTime;

pub(super) async fn plan(ctx: &Ctx) -> Result<Category, String> {
    plan_with(ctx, ctx.older_than_days()).await
}

/// Folders last changed within `window` (and over an hour ago).
pub(super) async fn plan_with(ctx: &Ctx, window: Window) -> Result<Category, String> {
    // Every row, whatever its state: an account the app still knows keeps its folder.
    let ids: HashSet<String> = sqlx::query_scalar("SELECT id FROM azure_accounts")
        .fetch_all(&ctx.db)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let root = crate::azure_sandbox::accounts_root(&ctx.app_data);
    let fresh = SystemTime::from(ctx.now) - FRESH;
    tokio::task::spawn_blocking(move || plan_in(&root, &ids, &window, fresh)).await.map_err(|e| e.to_string())
}

fn plan_in(root: &Path, ids: &HashSet<String>, window: &Window, fresh: SystemTime) -> Category {
    let mut category = Category::new(CAT_AZURE_ORPHANS);
    let Ok(entries) = std::fs::read_dir(root) else { return category };
    for entry in entries.flatten() {
        // A link at the top is never an account folder of ours; a name the app
        // cannot have made (not an account id) is left alone too.
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_string) else { continue };
        if crate::azure_sandbox::account_dir_in(root, &name).is_none() || ids.contains(&name) {
            continue;
        }
        let dir = entry.path();
        let Some(changed) = fs_safe::newest_mtime(&dir).filter(|t| window.contains_time(*t)) else { continue };
        let size = fs_safe::size_of(&dir);
        // An `az login` may still be writing here (a time ahead of the clock counts as fresh).
        if changed >= fresh {
            category.kept_items += 1;
            category.kept_bytes += size.0;
            continue;
        }
        category.items.push(Item { target: Target::AccountDir { root: root.to_path_buf(), path: dir }, bytes: size.0, files: size.1 });
    }
    category
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, remove_db_dir, temp_dir, write};
    use crate::storage_cleanup::tests::{picked_path, test_db};
    use crate::storage_cleanup::{apply, Plan};

    const OLD: &str = "aaaaaaaa-aaaa-aaaa-aaaa-aaaaaaaaaaaa";
    const NEW: &str = "bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbbbbbbb";
    const LIVE: &str = "11111111-1111-1111-1111-111111111111";

    /// `dir` and everything in it, `days` old; links keep their own time.
    fn age(dir: &Path, days: u64) {
        for entry in walkdir::WalkDir::new(dir).follow_links(false).contents_first(true) {
            let entry = entry.unwrap();
            if !entry.path_is_symlink() {
                backdate(entry.path(), days_ago(days));
            }
        }
    }

    fn sign_in(dir: &Path) {
        write(&dir.join("azureProfile.json"));
        write(&dir.join("msal_token_cache.json"));
    }

    fn ctx(db: &crate::db::Db, app_data: &Path, manual: bool) -> Ctx {
        Ctx { home: None, temp: app_data.join("no-tmp"), manual, ..Ctx::new(db.clone(), app_data.to_path_buf(), 30, crate::runs::new_registry(), None) }
    }

    #[tokio::test]
    async fn an_old_orphan_goes_and_live_or_fresh_folders_stay() {
        let base = temp_dir("azure-orphans");
        let db = test_db(&base).await;
        let root = base.join("azure-accounts");
        sqlx::query("INSERT INTO azure_accounts (id, label, created_at) VALUES (?, 'live', 'c')").bind(LIVE).execute(&db).await.unwrap();
        for id in [OLD, NEW, LIVE] {
            sign_in(&root.join(id));
        }
        // Not a folder the app makes: a file at the top, a name no account id has.
        write(&root.join("stray.txt"));
        write(&root.join("has space/azureProfile.json"));
        for path in [root.join(OLD), root.join(LIVE), root.join("stray.txt"), root.join("has space")] {
            age(&path, 90);
        }

        for manual in [false, true] {
            let planned = plan(&ctx(&db, &base, manual)).await.unwrap();
            let picked: Vec<_> = planned.items.iter().map(picked_path).collect();
            assert_eq!(picked, [root.join(OLD)], "manual: {manual}");
        }
        // Any window: a folder changed within the hour is kept, counted.
        let all_time = plan_with(&ctx(&db, &base, false), Window::default()).await.unwrap();
        let picked: Vec<_> = all_time.items.iter().map(picked_path).collect();
        assert_eq!((picked, all_time.kept_items), (vec![root.join(OLD)], 1));

        let ctx = ctx(&db, &base, false);
        let category = plan(&ctx).await.unwrap();
        let outcome = apply(&ctx, Plan { categories: vec![category] }).await;
        assert_eq!((outcome.files, outcome.errors), (2, 0));
        assert!(!root.join(OLD).exists());
        for kept in [root.join(NEW), root.join(LIVE), root.join("stray.txt"), root.join("has space")] {
            assert!(kept.exists(), "{}", kept.display());
        }
        db.close().await;
        remove_db_dir(&base);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_link_is_never_followed() {
        let base = temp_dir("azure-orphans-link");
        let db = test_db(&base).await;
        let root = base.join("azure-accounts");
        let outside = base.join("outside");
        write(&outside.join("dir/azureProfile.json"));
        write(&outside.join("secret.json"));
        age(&outside, 90);
        sign_in(&root.join(OLD));
        std::os::unix::fs::symlink(outside.join("secret.json"), root.join(OLD).join("linked.json")).unwrap();
        // A link at the top named like an account, to a folder outside the root.
        std::os::unix::fs::symlink(outside.join("dir"), root.join("cccccccc-cccc-cccc-cccc-cccccccccccc")).unwrap();
        age(&root.join(OLD), 90);

        let ctx = ctx(&db, &base, false);
        let category = plan(&ctx).await.unwrap();
        let picked: Vec<_> = category.items.iter().map(picked_path).collect();
        assert_eq!(picked, [root.join(OLD)]);
        let outcome = apply(&ctx, Plan { categories: vec![category] }).await;
        assert_eq!(outcome.errors, 0);
        assert!(!root.join(OLD).exists());
        assert!(outside.join("secret.json").exists() && outside.join("dir/azureProfile.json").exists());
        db.close().await;
        remove_db_dir(&base);
    }

    /// An unreadable table must never look like "no account uses it".
    #[tokio::test]
    async fn an_unreadable_account_table_plans_nothing() {
        let base = temp_dir("azure-orphans-no-table");
        let db = test_db(&base).await;
        sign_in(&base.join("azure-accounts").join(OLD));
        age(&base.join("azure-accounts").join(OLD), 90);
        sqlx::query("DROP TABLE azure_accounts").execute(&db).await.unwrap();
        assert!(plan_with(&ctx(&db, &base, false), Window::default()).await.is_err());
        assert!(base.join("azure-accounts").join(OLD).exists());
        db.close().await;
        remove_db_dir(&base);
    }
}
