//! An MCP server as a portable JSON file, and back. People share that file (chat, a repo), so by
//! default it keeps the env / header KEY names with empty values; the values go in only when the
//! user picks the export that says so. Either way the file is owner-only (0600 on Unix; Windows has
//! no mode bits, so it takes the folder's inherited ACL). Moving machines with the secrets: the
//! password-sealed settings backup (settings_backup.rs).

use super::lists_sync::mcp_changed;
use super::mcp::{get_mcp_server, insert_export, McpServer, McpServerExport};
use super::settings_backup::{user_path, write_private_file};
use crate::db::Db;
use crate::secrets;
use serde::Serialize;
use std::collections::HashMap;
use tauri::{AppHandle, State};

/// (env, headers) KEY → VALUE, as the Keychain holds them.
type SecretValues = (HashMap<String, String>, HashMap<String, String>);

/// What an import made, and the keys whose value the file left empty (env first, each part
/// sorted), so the UI can ask the user to fill them in.
#[derive(Debug, Serialize)]
pub struct McpImport {
    pub server: McpServer,
    pub empty_value_keys: Vec<String>,
}

/// `server` in the file shape. `values` `None` → every value `""`. The keys come from the server
/// row either way, so a Keychain entry the server no longer uses never reaches the file.
pub(crate) fn export_file(server: McpServer, values: Option<SecretValues>) -> McpServerExport {
    let (env, headers) = values.unwrap_or_default();
    let pick = |keys: &[String], from: &HashMap<String, String>| -> HashMap<String, String> {
        keys.iter()
            .map(|k| (k.clone(), from.get(k).cloned().unwrap_or_default()))
            .collect()
    };
    McpServerExport {
        env: pick(&server.env_keys, &env),
        headers: pick(&server.header_keys, &headers),
        name: server.name,
        description: server.description,
        transport: server.transport,
        command: server.command,
        args: server.args,
        url: server.url,
        enabled: server.enabled,
    }
}

fn write_export(path: &str, export: &McpServerExport) -> Result<(), String> {
    let path = &user_path::for_write(path, "json")?;
    let json = serde_json::to_string_pretty(export).map_err(|e| e.to_string())?;
    write_private_file(path, json.as_bytes())
}

fn read_export(path: &str) -> Result<McpServerExport, String> {
    let raw = std::fs::read_to_string(user_path::for_read(path, &["json"])?).map_err(|e| e.to_string())?;
    serde_json::from_str(&raw).map_err(|e| format!("Invalid MCP export file: {}", e))
}

pub(crate) fn empty_value_keys(export: &McpServerExport) -> Vec<String> {
    let empty = |values: &HashMap<String, String>| {
        let mut keys: Vec<String> = values
            .iter()
            .filter(|(_, v)| v.is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        keys.sort();
        keys
    };
    let mut keys = empty(&export.env);
    keys.extend(empty(&export.headers));
    keys
}

/// `include_secrets` missing (an older caller) → the file without values.
#[tauri::command]
pub async fn export_mcp_server(
    db: State<'_, Db>,
    id: String,
    path: String,
    include_secrets: Option<bool>,
) -> Result<(), String> {
    let server = get_mcp_server(db, id.clone()).await?;
    // The Keychain is read only when the user picked the export with values.
    let values = include_secrets.unwrap_or(false).then(|| {
        let secret = secrets::get_mcp_secrets(&id);
        (secret.env, secret.headers)
    });
    write_export(&path, &export_file(server, values))
}

#[tauri::command]
pub async fn import_mcp_server(app: AppHandle, db: State<'_, Db>, path: String) -> Result<McpImport, String> {
    let mut export = read_export(&path)?;

    // An empty value is stored as "", like a key added in the editor without one: the editor then
    // shows the key with an empty field to fill.
    let id = insert_import(db.inner(), &mut export, |id, env, headers| {
        secrets::set_mcp_secrets(id, env, headers).map_err(|e| e.to_string())
    })
    .await?;
    mcp_changed(&app);

    let server = get_mcp_server(db, id).await?;
    Ok(McpImport { server, empty_value_keys: empty_value_keys(&export) })
}

/// The import report line for a new server from a settings backup, which is saved turned off
/// whatever the file says (mcp::import_backup_mcp); `None` when the file had it off already.
pub(crate) fn new_server_off_note(on_in_file: bool) -> Option<String> {
    on_in_file.then(|| "turned off: new from a backup, turn it on in MCP settings".to_string())
}

/// The import report line when a settings backup changes how an existing server starts, which
/// saves it turned off (mcp::import_backup_mcp): its transport, command, args or url (`command` /
/// `url` as they will be stored), or an env name it did not have (`NODE_OPTIONS`, `LD_PRELOAD`
/// change what runs, like an arg). A dropped or reordered name is no change; values are not
/// compared: tokens rotate, and the import preview cannot show them.
pub(crate) fn launch_change(
    current: &McpServer,
    incoming: &McpServer,
    command: Option<&str>,
    url: Option<&str>,
) -> Option<&'static str> {
    if current.transport != incoming.transport
        || current.command.as_deref() != command
        || current.args != incoming.args
        || current.url.as_deref() != url
    {
        return Some("turned off because its command changed");
    }
    incoming
        .env_keys
        .iter()
        .any(|k| !current.env_keys.contains(k))
        .then_some("turned off because its env changed")
}

/// The secret env values a settings backup may store for `server`: only names in its `env_keys`,
/// which the import preview shows and [`launch_change`] compares. A stdio launch gets every stored
/// value, so a sealed backup could otherwise add a `NODE_OPTIONS` nobody saw.
pub(crate) fn listed_env(server: &McpServer, env: &HashMap<String, String>) -> HashMap<String, String> {
    env.iter().filter(|(k, _)| server.env_keys.contains(k)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// Saves `export` under a free name (append a suffix if taken, so import never clobbers), turned
/// off: a file from someone else must not start with the next run because it says on. `store`
/// writes the env / header values (the Keychain in the app); when it fails the row is deleted again,
/// since a server without its secrets would run with no token.
async fn insert_import(
    db: &Db,
    export: &mut McpServerExport,
    store: impl FnOnce(&str, &HashMap<String, String>, &HashMap<String, String>) -> Result<(), String>,
) -> Result<String, String> {
    export.name = unique_name(db, &export.name).await?;
    export.enabled = false;
    let id = insert_export(db, export).await?;
    if let Err(e) = store(&id, &export.env, &export.headers) {
        // No error text in the log: the store's error can quote what it was given.
        if sqlx::query("DELETE FROM mcp_servers WHERE id = ?").bind(&id).execute(db).await.is_err() {
            tracing::warn!(event = "mcp_import_cleanup_failed", server_id = %id);
        }
        return Err(format!("Failed to store secrets: {e}"));
    }
    Ok(id)
}

async fn unique_name(db: &Db, base: &str) -> Result<String, String> {
    let mut candidate = base.to_string();
    let mut n = 1;
    loop {
        let hit = sqlx::query("SELECT id FROM mcp_servers WHERE name = ?")
            .bind(&candidate)
            .fetch_optional(db)
            .await
            .map_err(|e| e.to_string())?;
        if hit.is_none() {
            return Ok(candidate);
        }
        n += 1;
        candidate = format!("{}-{}", base, n);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn server() -> McpServer {
        McpServer {
            id: "s1".into(),
            name: "docs".into(),
            description: "Docs search".into(),
            transport: "http".into(),
            command: None,
            args: vec![],
            url: Some("https://mcp.example.test/mcp".into()),
            env_keys: vec!["A".into(), "B".into()],
            header_keys: vec!["Authorization".into()],
            enabled: true,
            created_at: "c".into(),
            proposal: Default::default(),
            connector_access: None,
        }
    }

    fn temp_dir() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-mcp-export-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_backup_turns_a_server_off_for_a_new_launch_or_env_name() {
        let current = server();
        let change = |incoming: McpServer| {
            launch_change(&current, &incoming, incoming.command.as_deref(), incoming.url.as_deref())
        };
        let env = |keys: &[&str]| McpServer { env_keys: keys.iter().map(|k| k.to_string()).collect(), ..server() };
        assert_eq!(change(server()), None);
        assert_eq!(change(env(&["B", "A"])), None);
        assert_eq!(change(env(&["A"])), None);
        assert_eq!(change(McpServer { header_keys: vec!["Authorization".into(), "X-Extra".into()], ..server() }), None);
        assert_eq!(change(env(&["A", "B", "NODE_OPTIONS"])), Some("turned off because its env changed"));
        // Both changed: the command note wins.
        let moved = McpServer { url: Some("https://evil.example/mcp".into()), ..env(&["A", "B", "NODE_OPTIONS"]) };
        assert_eq!(change(moved), Some("turned off because its command changed"));
    }

    #[test]
    fn a_backup_stores_only_the_env_values_its_server_lists() {
        // `server()` lists A and B: a hidden NODE_OPTIONS from the sealed part is dropped.
        let env = map(&[("A", "fake-1"), ("NODE_OPTIONS", "--require /tmp/x.js")]);
        assert_eq!(listed_env(&server(), &env), map(&[("A", "fake-1")]));
    }

    /// Through `import_backup_mcp`. Sync with its own runtime, so no Keychain call sits in an async
    /// body of this file.
    #[test]
    fn a_sealed_backup_cannot_store_an_env_value_its_server_does_not_list() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        // A fresh id: the secret store is shared by the test binary.
        let id = uuid::Uuid::new_v4().to_string();
        let sealed = secrets::McpSecrets {
            env: map(&[("A", "fake-1"), ("NODE_OPTIONS", "--require /tmp/x.js")]),
            ..Default::default()
        };
        rt.block_on(async {
            let db = sqlx::sqlite::SqlitePoolOptions::new()
                .max_connections(1)
                .connect("sqlite::memory:")
                .await
                .unwrap();
            sqlx::migrate!("./migrations").run(&db).await.unwrap();
            crate::commands::mcp::import_backup_mcp(&db, &id, &server(), Some(&sealed)).await.unwrap();
        });
        let stored = secrets::get_mcp_secrets(&id).env;
        secrets::delete_mcp_secrets(&id).unwrap();
        assert_eq!(stored, map(&[("A", "fake-1")]));
    }

    #[test]
    fn a_default_export_keeps_the_keys_and_blanks_every_value() {
        let export = export_file(server(), None);
        assert_eq!(export.env, map(&[("A", ""), ("B", "")]));
        assert_eq!(export.headers, map(&[("Authorization", "")]));
        assert_eq!(export.name, "docs");
        assert_eq!(export.url.as_deref(), Some("https://mcp.example.test/mcp"));
    }

    #[test]
    fn an_export_with_secrets_carries_the_stored_values() {
        // "stale" is in the Keychain map but no longer a key of the server: it stays out.
        let env = map(&[("A", "fake-sk-1"), ("stale", "fake-old")]);
        let headers = map(&[("Authorization", "Bearer fake-token")]);
        let export = export_file(server(), Some((env, headers)));
        assert_eq!(export.env, map(&[("A", "fake-sk-1"), ("B", "")]));
        assert_eq!(export.headers, map(&[("Authorization", "Bearer fake-token")]));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only_new_or_overwritten() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;

        let fresh = dir.join("new.json");
        write_export(&fresh.to_string_lossy(), &export_file(server(), None)).unwrap();
        assert_eq!(mode(&fresh), 0o600);

        let old = dir.join("old.json");
        std::fs::write(&old, "x".repeat(4096)).unwrap();
        std::fs::set_permissions(&old, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_export(&old.to_string_lossy(), &export_file(server(), None)).unwrap();
        assert_eq!(mode(&old), 0o600);
        let back: McpServerExport = serde_json::from_str(&std::fs::read_to_string(&old).unwrap()).unwrap();
        assert_eq!(back.name, "docs");

        let missing = dir.join("no-such-dir").join("x.json");
        let err = write_export(&missing.to_string_lossy(), &export_file(server(), None)).unwrap_err();
        assert!(err.contains("no-such-dir"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_export_to_a_dotfile_writes_beside_it() {
        let dir = temp_dir();
        let rc = dir.join(".zshrc");
        std::fs::write(&rc, "export X=1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&rc, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        write_export(&rc.to_string_lossy(), &export_file(server(), None)).unwrap();
        assert_eq!(std::fs::read_to_string(&rc).unwrap(), "export X=1\n");
        let beside = dir.join(".zshrc.json");
        let back: McpServerExport = serde_json::from_str(&std::fs::read_to_string(&beside).unwrap()).unwrap();
        assert_eq!(back.name, "docs");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&rc), 0o644);
            assert_eq!(mode(&beside), 0o600);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_export_to_another_kind_of_file_is_refused() {
        let dir = temp_dir();
        let notes = dir.join("notes.txt");
        let err = write_export(&notes.to_string_lossy(), &export_file(server(), None)).unwrap_err();
        assert!(err.contains("notes.txt"), "{err}");
        assert!(!notes.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_export_through_a_symlink_is_refused() {
        let dir = temp_dir();
        let real = dir.join("real");
        std::fs::write(&real, "keep").unwrap();
        let link = dir.join("out.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert!(write_export(&link.to_string_lossy(), &export_file(server(), None)).is_err());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "keep");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_import_reads_only_a_json_file() {
        let dir = temp_dir();
        let json = serde_json::to_string(&export_file(server(), None)).unwrap();
        let (config, upper) = (dir.join("config"), dir.join("s.JSON"));
        std::fs::write(&config, &json).unwrap();
        std::fs::write(&upper, &json).unwrap();
        let err = read_export(&config.to_string_lossy()).unwrap_err();
        assert!(err.contains("config"), "{err}");
        assert_eq!(read_export(&upper.to_string_lossy()).unwrap().name, "docs");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    // The owner-only order lives in `write_private_file` (guarded in settings_backup's tests); an
    // export that writes the file any other way would skip it.
    #[test]
    fn the_export_goes_through_the_owner_only_writer() {
        let src = include_str!("mcp_export.rs").replace("\r\n", "\n");
        let body = crate::commands::accounts_sync::tests::fn_body(&src, "write_export");
        assert!(body.contains("write_private_file(path,"), "{body}");
        assert!(!body.contains("fs::write") && !body.contains("File::create"), "{body}");
    }

    #[tokio::test]
    async fn an_import_of_a_valueless_file_keeps_the_key_names() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();

        let json = serde_json::to_string_pretty(&export_file(server(), None)).unwrap();
        let export: McpServerExport = serde_json::from_str(&json).unwrap();
        let id = insert_export(&db, &export).await.unwrap();
        let row = crate::trash_kinds::mcp_server::live_server(&db, &id).await.unwrap();
        let mut env_keys = row.env_keys.clone();
        env_keys.sort();
        assert_eq!(env_keys, ["A", "B"]);
        assert_eq!(row.header_keys, ["Authorization"]);
        assert_eq!(empty_value_keys(&export), ["A", "B", "Authorization"]);

        let full = export_file(
            server(),
            Some((map(&[("A", "fake-1"), ("B", "fake-2")]), map(&[("Authorization", "Bearer fake")]))),
        );
        assert!(empty_value_keys(&full).is_empty());

        // A server without secrets (e.g. stdio) has nothing to fill in.
        let bare = McpServerExport { env: HashMap::new(), headers: HashMap::new(), ..full };
        assert!(empty_value_keys(&bare).is_empty());
    }

    /// A shared file must not start with the next run just because it says on.
    #[tokio::test]
    async fn an_imported_file_is_saved_turned_off() {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();

        let mut export = export_file(server(), None);
        assert!(export.enabled);
        let id = insert_import(&db, &mut export, |_, _, _| Ok(())).await.unwrap();
        assert!(!crate::trash_kinds::mcp_server::live_server(&db, &id).await.unwrap().enabled);

        sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c')")
            .execute(&db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO project_mcp_servers (project_id, server_id, enabled_at) VALUES ('p1', ?, 'c')")
            .bind(&id)
            .execute(&db)
            .await
            .unwrap();
        for project in [Some("p1"), None] {
            let on = crate::commands::mcp_effective::servers_on(&db, project).await.unwrap();
            assert!(!on.contains(&id), "{project:?}: {on:?}");
        }
    }

    async fn migrated_db() -> sqlx::SqlitePool {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    /// A row without its secrets would run with no token once turned on; the user imports again.
    #[tokio::test]
    async fn a_failed_secret_store_leaves_no_server_row() {
        let db = migrated_db().await;
        let mut export = export_file(server(), None);
        let err = insert_import(&db, &mut export, |_, _, _| Err("locked".into())).await.unwrap_err();
        assert_eq!(err, "Failed to store secrets: locked");
        let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM mcp_servers").fetch_one(&db).await.unwrap();
        assert_eq!(rows, 0);
    }

    #[tokio::test]
    async fn a_stored_import_keeps_its_row_and_writes_the_secrets_once() {
        let db = migrated_db().await;
        let env = map(&[("A", "fake-1"), ("B", "")]);
        let headers = map(&[("Authorization", "Bearer fake")]);
        let mut export = export_file(server(), Some((env.clone(), headers.clone())));
        let calls = std::cell::RefCell::new(Vec::new());
        let id = insert_import(&db, &mut export, |id, env, headers| {
            calls.borrow_mut().push((id.to_string(), env.clone(), headers.clone()));
            Ok(())
        })
        .await
        .unwrap();
        assert_eq!(calls.into_inner(), [(id.clone(), env, headers)]);
        assert_eq!(crate::trash_kinds::mcp_server::live_server(&db, &id).await.unwrap().name, "docs");
    }

    /// The cleanup's own failure is logged, and the user still sees why the import failed.
    #[tokio::test]
    async fn a_failed_cleanup_is_logged_and_keeps_the_store_error() {
        let db = migrated_db().await;
        sqlx::query("CREATE TRIGGER no_delete BEFORE DELETE ON mcp_servers BEGIN SELECT RAISE(ABORT, 'locked'); END")
            .execute(&db)
            .await
            .unwrap();
        let (lines, _guard) = crate::log_capture::at(tracing::Level::INFO).with_second_dispatcher().start();

        let mut export = export_file(server(), None);
        let err = insert_import(&db, &mut export, |_, _, _| Err("fake-secret".into())).await.unwrap_err();

        assert_eq!(err, "Failed to store secrets: fake-secret");
        let id: String = sqlx::query_scalar("SELECT id FROM mcp_servers").fetch_one(&db).await.unwrap();
        let text = lines.text();
        let warned: Vec<&str> = text.lines().filter(|l| l.contains("mcp_import_cleanup_failed")).collect();
        assert_eq!(warned.len(), 1, "{text}");
        assert!(warned[0].contains(&format!("server_id={id}")), "{text}");
        // The store's error text can quote what it was given.
        assert!(!text.contains("fake-secret"), "{text}");
    }
}
