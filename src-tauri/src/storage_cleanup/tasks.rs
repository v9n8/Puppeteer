//! Orphaned task files: issue / PR markdown in a project's task folder
//! (`DataRoot::tasks_dir`) that no run points at (the Storage table's orphan row, `commands::storage`),
//! last changed more than N days ago. Files skills write there are never task
//! files, so they are never picked.

use super::breakdown::Window;
use super::{Category, Ctx, Item, CAT_TASK_ORPHANS};
use crate::commands::storage::{is_puppeteer_task_file, project_paths, try_referenced_run_paths};
use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use walkdir::WalkDir;

pub(super) async fn plan(ctx: &Ctx) -> Result<Category, String> {
    plan_with(ctx, ctx.older_than_days(), None).await
}

/// Orphans last changed within `window`, in every project or in `project_id`'s.
pub(super) async fn plan_with(ctx: &Ctx, window: Window, project_id: Option<&str>) -> Result<Category, String> {
    let referenced = try_referenced_run_paths(&ctx.db).await?;
    // A path can belong to two project rows (removed, then added again).
    let root = crate::data_root::get();
    let dirs: BTreeSet<PathBuf> = match project_id {
        None => root.tasks_dirs_to_scan(&project_paths(&ctx.db).await).into_iter().collect(),
        Some(id) => sqlx::query_scalar::<_, String>("SELECT path FROM projects WHERE id = ?")
            .bind(id)
            .fetch_optional(&ctx.db)
            .await
            .map_err(|e| e.to_string())?
            .map(|path| root.tasks_dir(path))
            .into_iter()
            .collect(),
    };
    tokio::task::spawn_blocking(move || plan_in(&dirs, &referenced, &window)).await.map_err(|e| e.to_string())
}

fn plan_in(dirs: &BTreeSet<PathBuf>, referenced: &HashSet<String>, window: &Window) -> Category {
    let mut category = Category::new(CAT_TASK_ORPHANS);
    for dir in dirs {
        for entry in WalkDir::new(dir).follow_links(false).into_iter().filter_map(|e| e.ok()) {
            let path = entry.path();
            if !entry.file_type().is_file()
                || !is_puppeteer_task_file(path)
                || referenced.contains(path.to_string_lossy().as_ref())
            {
                continue;
            }
            let Ok(meta) = entry.metadata() else { continue };
            if !meta.modified().is_ok_and(|t| window.contains_time(t)) {
                continue;
            }
            category.items.push(Item::path(dir, path.to_path_buf(), (meta.len(), 1)));
        }
    }
    category
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage_cleanup::tests::picked_path;
    use crate::storage_cleanup::fs_safe::tests::{backdate, days_ago, temp_dir, write};

    #[test]
    fn only_an_old_unreferenced_task_file_goes() {
        let dir = temp_dir("tasks");
        let files = ["a/issue-1/issue.md", "a/issue-2/issue.md", "a/issue-3/issue.md", "a/issue-1/pr-draft.md"];
        for rel in files {
            write(&dir.join(rel));
            backdate(&dir.join(rel), days_ago(90));
        }
        write(&dir.join("a/issue-4/pr.md"));
        // Joined part by part, as `TaskLocation::file` writes it: matched as a string.
        let referenced: HashSet<String> = [dir.join("a").join("issue-2").join("issue.md").to_string_lossy().into_owned()].into();
        let category = plan_in(&[dir.clone()].into(), &referenced, &Window::before(days_ago(30).into()));
        let mut picked: Vec<_> = category.items.iter().map(picked_path).collect();
        picked.sort();
        assert_eq!(picked, [dir.join("a/issue-1/issue.md"), dir.join("a/issue-3/issue.md")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
