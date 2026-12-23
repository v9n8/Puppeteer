//! Pastes saved as files: `<app data>/pastes/<run_id>/` (`commands::paste_as_file`).
//! A run's folder goes with the run when it is purged; this only takes a folder
//! whose run no longer exists (a merged card's folder: whose kept run no longer
//! exists). The age guard matters too: a paste is saved before its run row exists.

use super::breakdown::Window;
use super::{fs_safe, Category, Ctx, Item, CAT_PASTES};
use std::collections::HashSet;
use std::path::Path;
use std::time::SystemTime;

pub(super) async fn plan(ctx: &Ctx) -> Result<Category, String> {
    plan_with(ctx, ctx.older_than_days(), None).await
}

/// Orphan folders last changed within `window`. One changed at or after
/// `fresh` is kept: its run may not be saved yet.
pub(super) async fn plan_with(ctx: &Ctx, window: Window, fresh: Option<SystemTime>) -> Result<Category, String> {
    let runs: HashSet<String> = sqlx::query_scalar("SELECT id FROM runs")
        .fetch_all(&ctx.db)
        .await
        .map_err(|e| e.to_string())?
        .into_iter()
        .collect();
    let root = ctx.app_data.join("pastes");
    tokio::task::spawn_blocking(move || plan_in(&root, &runs, &window, fresh)).await.map_err(|e| e.to_string())
}

fn plan_in(root: &Path, runs: &HashSet<String>, window: &Window, fresh: Option<SystemTime>) -> Category {
    let mut category = Category::new(CAT_PASTES);
    let Ok(entries) = std::fs::read_dir(root) else { return category };
    for entry in entries.flatten() {
        if !entry.file_type().is_ok_and(|t| t.is_dir()) {
            continue;
        }
        let path = entry.path();
        if entry.file_name().to_str().is_none_or(|run_id| runs.contains(run_id)) || owned(&path, runs) {
            continue;
        }
        let Some(changed) = fs_safe::newest_mtime(&path).filter(|t| window.contains_time(*t)) else { continue };
        let size = fs_safe::size_of(&path);
        if fresh.is_some_and(|fresh| changed >= fresh) {
            category.kept_items += 1;
            category.kept_bytes += size.0;
            continue;
        }
        category.items.push(Item::path(root, path, size));
    }
    category
}

/// A merged card's folder, handed over to a run that still exists.
pub(super) fn owned(dir: &Path, runs: &HashSet<String>) -> bool {
    crate::commands::session_merge::merged_owner(dir).is_some_and(|id| runs.contains(&id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage_cleanup::tests::picked_path;
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, temp_dir, write};

    fn before(days: u64) -> Window {
        Window::before(days_ago(days).into())
    }

    #[test]
    fn only_an_old_orphan_paste_goes() {
        let root = temp_dir("pastes");
        for (run_id, age) in [("live-old", 90), ("orphan-old", 90), ("orphan-new", 2)] {
            let file = root.join(run_id).join("paste-1.txt");
            write(&file);
            backdate(&file, days_ago(age));
            backdate(&root.join(run_id), days_ago(age));
        }
        let runs: HashSet<String> = ["live-old".to_string()].into();
        let category = plan_in(&root, &runs, &before(30), None);
        let picked: Vec<_> = category.items.iter().map(picked_path).collect();
        assert_eq!(picked, [root.join("orphan-old")]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_old_orphan_with_queued_images_goes_too() {
        // `save_pasted_image` writes into the same per-run folder, so the orphan rule covers it.
        let root = temp_dir("pastes-images");
        let image = crate::commands::paste_as_file::save_image_in(&root, "orphan", "image/png", "eA==").unwrap();
        backdate(&image, days_ago(90));
        backdate(&root.join("orphan"), days_ago(90));
        let category = plan_in(&root, &HashSet::new(), &before(30), None);
        let picked: Vec<_> = category.items.iter().map(picked_path).collect();
        assert_eq!(picked, [root.join("orphan")]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Its run may not be saved yet: counted as kept, never picked.
    #[test]
    fn an_orphan_changed_after_fresh_is_kept() {
        let root = temp_dir("pastes-recent");
        write(&root.join("orphan/p.txt"));
        let category = plan_in(&root, &HashSet::new(), &Window::default(), Some(days_ago(1)));
        assert_eq!((category.items.len(), category.kept_items), (0, 1));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_new_file_inside_keeps_an_old_orphan_folder() {
        let root = temp_dir("pastes-fresh");
        write(&root.join("orphan/old.txt"));
        backdate(&root.join("orphan/old.txt"), days_ago(90));
        write(&root.join("orphan/new.txt"));
        backdate(&root.join("orphan"), days_ago(90));
        assert!(plan_in(&root, &HashSet::new(), &before(30), None).items.is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A merged card's pastes stay while the run it was merged into lives.
    #[test]
    fn a_merged_card_folder_goes_only_with_its_kept_run() {
        let root = temp_dir("pastes-merged");
        let file = root.join("merged/paste-1.txt");
        write(&file);
        crate::commands::session_merge::hand_over(&root, "merged", "kept");
        backdate(&file, days_ago(90));
        backdate(&root.join("merged/.merged-into"), days_ago(90));
        backdate(&root.join("merged"), days_ago(90));
        let live: HashSet<String> = ["kept".to_string()].into();
        assert!(plan_in(&root, &live, &before(30), None).items.is_empty());
        let picked: Vec<_> = plan_in(&root, &HashSet::new(), &before(30), None).items.iter().map(picked_path).collect();
        assert_eq!(picked, [root.join("merged")]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
