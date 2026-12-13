//! Codex's Hooks and Plugins tabs: what its own config files declare, read-only. Global is
//! Codex's home (`hooks.json`, `config.toml`), a project its `.codex/` folder (Codex loads that
//! layer only for a trusted project). A standalone `hooks.json` and the inline `[hooks]` of
//! `config.toml` stay apart: their rows carry the file and an id of their own. Of `config.toml`
//! only `hooks` and each `plugins.<name>.enabled` leave the file, and a parse error says where,
//! never what (the file can hold tokens). A plugin row is a declaration of this layer only: it
//! says neither whether the plugin is installed nor whether it ends up enabled.

use super::{error_item, listed_hooks, ConfigItem, ConfigKind, ConfigSource, PluginInfo};
use crate::commands::library_disk::{folder_allowed, read_text, LibraryScope};
use crate::remote::guard::SecretPaths;
use serde_json::Value;
use std::fs;
use std::path::Path;

/// The text of `rel` under `base`, `None` when there is no file. A link must stay in the base and
/// out of a credential store, as the Library's folders.
pub(in crate::commands::library_disk) fn read_config(base: &Path, rel: &str, secret: &SecretPaths) -> Result<Option<String>, String> {
    let at = base.join(rel);
    if fs::symlink_metadata(&at).is_err() {
        return Ok(None);
    }
    let real_base = fs::canonicalize(base).map_err(|_| format!("Folder not found: {}", base.display()))?;
    let real = fs::canonicalize(&at).map_err(|_| format!("{} is a link to something that doesn't exist", at.display()))?;
    if !folder_allowed(&real, &real_base, Path::new(rel), secret) {
        return Err(format!("{} leads outside {} — Puppeteer won't open it", at.display(), base.display()));
    }
    if !real.is_file() {
        return Err(format!("{} is not a file", at.display()));
    }
    read_text(&real).map(Some)
}

/// Rows of `listed` get `tag` before their id, so the two files' rows never share one.
fn tagged(out: &mut Vec<ConfigItem>, tag: &str, listed: impl FnOnce(&mut Vec<ConfigItem>)) {
    let start = out.len();
    listed(out);
    for item in &mut out[start..] {
        item.id = format!("codex-{tag}:{}", item.id);
    }
}

fn plugin_row(key: &str, declared: &toml::Value, source: ConfigSource, file: &Path) -> ConfigItem {
    let enabled = declared.get("enabled").and_then(toml::Value::as_bool);
    ConfigItem {
        kind: ConfigKind::Plugin,
        id: format!("plugin:{}:{key}", source.as_str()),
        name: key.to_string(),
        description: String::new(),
        source,
        file: file.display().to_string(),
        error: None,
        hook: None,
        plugin: Some(PluginInfo {
            key: key.to_string(),
            marketplace: key.split_once('@').map(|(_, m)| m.to_string()),
            enabled,
            unknown: enabled.is_none() && declared.get("enabled").is_some(),
            installed: false,
            version: None,
            install_path: None,
            install_scope: None,
            parts: None,
        }),
    }
}

/// Every hook and plugin declaration in Codex's config layer at `base` (Codex's home for Global,
/// the project for a project).
#[cfg(test)]
pub(crate) fn scan_codex_config_at(base: &Path, scope: LibraryScope, secret: &SecretPaths) -> Vec<ConfigItem> {
    scan_codex_config_with_home(base, scope, secret, base)
}

pub(in crate::commands::library_disk) fn scan_codex_config_with_home(base: &Path, scope: LibraryScope, secret: &SecretPaths, config_home: &Path) -> Vec<ConfigItem> {
    let (source, dir) = match scope {
        LibraryScope::Global => (ConfigSource::User, ""),
        LibraryScope::Project => (ConfigSource::Project, ".codex/"),
    };
    let mut out = Vec::new();
    let rel = format!("{dir}hooks.json");
    let file = base.join(&rel);
    tagged(&mut out, "json", |out| match read_config(base, &rel, secret) {
        Ok(None) => {}
        Ok(Some(text)) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(map)) => {
                if let Some(hooks) = map.get("hooks") {
                    listed_hooks(hooks, false, source, &file, out);
                }
            }
            Ok(_) => out.push(error_item(ConfigKind::Hook, source, &file, 0, format!("{} is not a JSON object", file.display()))),
            Err(e) => out.push(error_item(
                ConfigKind::Hook,
                source,
                &file,
                0,
                format!("{} is not valid JSON (line {}, column {})", file.display(), e.line(), e.column()),
            )),
        },
        Err(e) => out.push(error_item(ConfigKind::Hook, source, &file, 0, e)),
    });
    let rel = format!("{dir}config.toml");
    let file = config_home.join(&rel);
    tagged(&mut out, "toml", |out| {
        let parsed = read_config(config_home, &rel, secret).and_then(|text| {
            text.map(|text| {
                text.parse::<toml::Table>().map_err(|e| {
                    let line = e.span().map_or(0, |s| text[..s.start.min(text.len())].matches('\n').count() + 1);
                    format!("{} is not valid TOML (line {line})", file.display())
                })
            })
            .transpose()
        });
        let table = match parsed {
            Ok(Some(table)) => table,
            Ok(None) => return,
            Err(e) => {
                out.push(error_item(ConfigKind::Hook, source, &file, 0, e.clone()));
                out.push(error_item(ConfigKind::Plugin, source, &file, 0, e));
                return;
            }
        };
        if let Some(hooks) = table.get("hooks") {
            match serde_json::to_value(hooks).map(|mut hooks| {
                if let Some(table) = hooks.as_object_mut() { table.remove("state"); }
                hooks
            }) {
                Ok(hooks) => listed_hooks(&hooks, false, source, &file, out),
                Err(_) => out.push(error_item(ConfigKind::Hook, source, &file, 0, format!("\"hooks\" in {} can't be read", file.display()))),
            }
        }
        match table.get("plugins") {
            None => {}
            Some(toml::Value::Table(plugins)) => {
                out.extend(plugins.iter().map(|(key, declared)| plugin_row(key, declared, source, &file)));
            }
            Some(_) => out.push(error_item(ConfigKind::Plugin, source, &file, 0, format!("\"plugins\" in {} is not a table", file.display()))),
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp() -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-codex-config-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join(".codex")).unwrap();
        fs::canonicalize(dir).unwrap()
    }

    #[test]
    fn hooks_and_plugin_declarations_of_both_files_and_nothing_else() {
        let p = tmp();
        let secret = SecretPaths::new(None, None);
        assert!(scan_codex_config_at(&p, LibraryScope::Project, &secret).is_empty(), "no file, no row");
        let hook = r#"{"matcher": "Bash", "hooks": [{"type": "command", "command": "./check.sh", "timeout": 5}]}"#;
        fs::write(p.join(".codex/hooks.json"), format!(r#"{{"hooks": {{"PreToolUse": [{hook}]}}, "token": "SECRET-JSON"}}"#)).unwrap();
        fs::write(
            p.join(".codex/config.toml"),
            "model = \"SECRET-MODEL\"\n[mcp_servers.x]\nenv = { KEY = \"SECRET-ENV\" }\n[[hooks.PreToolUse]]\nmatcher = \"Bash\"\n[[hooks.PreToolUse.hooks]]\ntype = \"command\"\ncommand = \"./check.sh\"\ntimeout = 5\n[plugins.\"docs@market\"]\nenabled = true\n[plugins.off]\nenabled = false\n",
        )
        .unwrap();
        let rows = scan_codex_config_at(&p, LibraryScope::Project, &secret);
        let ids: Vec<_> = rows.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids.len(), 4, "{ids:?}");
        // The same hook in both files: two rows, apart by file and id.
        let hooks: Vec<_> = rows.iter().filter(|r| r.kind == ConfigKind::Hook).collect();
        assert_eq!(hooks.len(), 2);
        assert!(hooks[0].id.starts_with("codex-json:hook:project:PreToolUse:") && Path::new(&hooks[0].file).ends_with(".codex/hooks.json"));
        assert!(hooks[1].id.starts_with("codex-toml:hook:project:PreToolUse:") && Path::new(&hooks[1].file).ends_with(".codex/config.toml"));
        assert!(hooks.iter().all(|h| h.hook.as_ref().is_some_and(|i| i.command == "./check.sh" && i.timeout == Some(5.0))));
        let plugins: Vec<_> = rows.iter().filter_map(|r| r.plugin.as_ref().map(|i| (i.key.as_str(), i.marketplace.as_deref(), i.enabled))).collect();
        assert_eq!(plugins, [("docs@market", Some("market"), Some(true)), ("off", None, Some(false))]);
        let shown = serde_json::to_string(&rows).unwrap();
        assert!(!shown.contains("SECRET"), "{shown}");

        // Unreadable is an error row, never an empty valid result; the message quotes nothing.
        fs::write(p.join(".codex/config.toml"), "token = \"SECRET\"\n[broken").unwrap();
        let rows = scan_codex_config_at(&p, LibraryScope::Project, &secret);
        let errors: Vec<_> = rows.iter().filter(|r| r.error.is_some()).collect();
        assert_eq!(errors.len(), 2, "a hook and a plugin row for the file");
        assert!(errors.iter().all(|r| r.error.as_deref().is_some_and(|e| e.contains("line 2") && !e.contains("SECRET"))));
        let _ = fs::remove_dir_all(&p);
    }

    #[test]
    fn global_reads_codex_home_itself() {
        let c = tmp();
        fs::write(c.join("config.toml"), "[plugins.p]\nenabled = \"yes\"\n").unwrap();
        let rows = scan_codex_config_at(&c, LibraryScope::Global, &SecretPaths::new(None, None));
        let plugin = rows[0].plugin.as_ref().unwrap();
        assert_eq!((rows[0].source, plugin.enabled, plugin.unknown), (ConfigSource::User, None, true));
        let _ = fs::remove_dir_all(&c);
    }
}
