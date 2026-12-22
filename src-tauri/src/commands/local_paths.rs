//! Small questions the UI asks about paths on this machine: whether a folder is
//! still there before revealing it (`stat_local_files`), and where the logs are
//! for *Help › Open logs* (`app_log_dir`). Not reachable from the phone
//! Controller (no allow-list action).

use serde::Serialize;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, Serialize)]
pub struct LocalFileStat {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub is_dir: bool,
    /// Set when the path can't be read (the other fields are then empty).
    pub error: Option<String>,
}

fn stat_one(path: String) -> LocalFileStat {
    let name = Path::new(&path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.clone());
    match fs::metadata(&path) {
        Ok(m) => LocalFileStat { path, name, size: m.len(), is_dir: m.is_dir(), error: None },
        Err(e) => LocalFileStat { path, name, size: 0, is_dir: false, error: Some(e.to_string()) },
    }
}

/// Size / kind of each path, or why it can't be read.
#[tauri::command]
pub async fn stat_local_files(paths: Vec<String>) -> Result<Vec<LocalFileStat>, String> {
    tokio::task::spawn_blocking(move || paths.into_iter().map(stat_one).collect())
        .await
        .map_err(|e| format!("join error: {e}"))
}

/// This machine's log folder (where `lib.rs` points the tracing file appender).
#[tauri::command]
pub fn app_log_dir() -> Result<String, String> {
    crate::data_root::root_dir()
        .map(|p| p.join("logs").to_string_lossy().into_owned())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-local-paths-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[tokio::test]
    async fn stats_a_file_and_a_folder() {
        let dir = temp_dir();
        let file = dir.join("a.txt");
        fs::write(&file, b"hello").unwrap();
        let paths = vec![file.to_string_lossy().into_owned(), dir.to_string_lossy().into_owned()];
        let stats = stat_local_files(paths).await.unwrap();
        assert_eq!((stats[0].name.as_str(), stats[0].size, stats[0].is_dir), ("a.txt", 5, false));
        assert!(stats[0].error.is_none());
        assert!(stats[1].is_dir && stats[1].error.is_none());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[tokio::test]
    async fn a_missing_path_reports_an_error() {
        let missing = temp_dir().join("gone");
        let stats = stat_local_files(vec![missing.to_string_lossy().into_owned()]).await.unwrap();
        assert_eq!(stats[0].name, "gone");
        assert!(stats[0].error.is_some());
        assert_eq!((stats[0].size, stats[0].is_dir), (0, false));
        fs::remove_dir_all(missing.parent().unwrap()).unwrap();
    }
}
