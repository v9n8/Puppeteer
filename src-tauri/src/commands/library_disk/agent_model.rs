//! A Claude agent file's `model:` wins over the app's sub-agent setting
//! (`runs/subagent_env.rs`), so turning a model off in Settings › Model does not stop the CLI
//! from running such an agent on it. The app cannot change that and never edits the file: it
//! only flags the agent so the person can fix its `model:` or turn the model back on.

use super::{ItemKind, LibraryItem};
use crate::model_policy::EnabledModels;

/// Flags every Claude agent whose `model:` (an id, or an alias through the scan's map) is off.
pub(super) fn mark_off_models(items: &mut [LibraryItem], enabled: &EnabledModels) {
    for it in items.iter_mut().filter(|it| it.kind == ItemKind::Agent && it.engine == "claude") {
        it.model_off = it.model.as_deref().is_some_and(|m| crate::model_policy::is_disabled("claude", m, enabled));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::library_disk::{scan_at, LibraryScope, Roots, APP_ID_PREFIX};
    use crate::model_policy::AliasMap;
    use crate::secret_paths::SecretPaths;
    use std::fs;
    use std::path::{Path, PathBuf};

    struct Fixture {
        dir: PathBuf,
        roots: Roots,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("puppeteer-library-agent-model-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(dir.join("home")).unwrap();
            fs::create_dir_all(dir.join("proj")).unwrap();
            let dir = fs::canonicalize(dir).unwrap();
            let home = dir.join("home");
            let app_data = home.join("Library/Application Support").join(format!("{APP_ID_PREFIX}.test"));
            let secret = SecretPaths::new(Some(&home), Some(&app_data));
            let roots = Roots { shared_prompts: None, shared_config: None, codex_host: None, claude_global: None, codex: home.join(".codex"), home, projects: vec![dir.join("proj")], secret };
            Fixture { dir, roots }
        }

        fn proj(&self) -> PathBuf {
            self.dir.join("proj")
        }

        /// Writes `rel` under `base` (test setup only).
        fn put(&self, base: &Path, rel: &str, content: &str) -> PathBuf {
            let path = base.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, content).unwrap();
            path
        }

        fn agent(&self, base: &Path, name: &str, model_line: &str) -> PathBuf {
            self.put(base, &format!(".claude/agents/{name}.md"), &format!("---\nname: {name}\ndescription: t\n{model_line}---\nBody\n"))
        }

        fn scan(&self, base: &Path, scope: LibraryScope, enabled: &EnabledModels) -> Vec<LibraryItem> {
            let mut items = scan_at(base, scope, None, &self.roots);
            mark_off_models(&mut items, enabled);
            items
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn aliases() -> AliasMap {
        AliasMap::from([("haiku".into(), "claude-haiku-5-5".into()), ("sonnet".into(), "claude-sonnet-5-5".into())])
    }

    /// Only Sonnet is on; Haiku (and its alias) is off.
    fn sonnet_only() -> EnabledModels {
        EnabledModels { claude: Some(vec!["claude-sonnet-5-5".into()]), ..Default::default() }.with_claude_aliases(aliases())
    }

    fn flag<'a>(items: &'a [LibraryItem], kind: ItemKind, name: &str) -> (Option<&'a str>, bool) {
        let it = items.iter().find(|it| it.kind == kind && it.name == name).unwrap_or_else(|| panic!("{name} not scanned"));
        (it.model.as_deref(), it.model_off)
    }

    #[test]
    fn a_claude_agent_is_marked_when_its_model_is_off() {
        let f = Fixture::new();
        let home = f.roots.home.clone();
        for (name, line) in [
            ("off-id", "model: claude-haiku-5-5\n"),
            ("off-alias", "model: haiku\n"),
            ("quoted", "model: \"haiku\"\n"),
            ("on-id", "model: claude-sonnet-5-5\n"),
            ("on-alias", "model: sonnet\n"),
            ("inherit", "model: inherit\n"),
            ("empty", "model:\n"),
            ("none", ""),
            ("unknown-alias", "model: opus\n"),
            ("other-engine", "model: gpt-5.5\n"),
        ] {
            f.agent(&home, name, line);
        }
        let items = f.scan(&home, LibraryScope::Global, &sonnet_only());
        let cases = [
            ("off-id", Some("claude-haiku-5-5"), true),
            ("off-alias", Some("haiku"), true),
            ("quoted", Some("haiku"), true),
            ("on-id", Some("claude-sonnet-5-5"), false),
            ("on-alias", Some("sonnet"), false),
            ("inherit", Some("inherit"), false),
            ("empty", None, false),
            ("none", None, false),
            ("unknown-alias", Some("opus"), false),
            ("other-engine", Some("gpt-5.5"), false),
        ];
        for (name, model, off) in cases {
            assert_eq!(flag(&items, ItemKind::Agent, name), (model, off), "{name}");
        }
    }

    #[test]
    fn only_claude_agents_are_checked() {
        let f = Fixture::new();
        let home = f.roots.home.clone();
        f.put(&home, ".claude/commands/c.md", "---\ndescription: t\nmodel: haiku\n---\nBody\n");
        f.put(&home, ".codex/agents/x.toml", "name = \"x\"\ndescription = \"t\"\ndeveloper_instructions = \"Do it\"\nmodel = \"claude-haiku-5-5\"\n");
        let items = f.scan(&home, LibraryScope::Global, &sonnet_only());
        assert_eq!(flag(&items, ItemKind::Command, "c"), (None, false));
        assert_eq!(flag(&items, ItemKind::Agent, "x"), (None, false));
    }

    #[test]
    fn a_project_agent_is_checked_against_the_global_list() {
        let f = Fixture::new();
        let proj = f.proj();
        f.agent(&proj, "p", "model: haiku\n");
        let items = f.scan(&proj, LibraryScope::Project, &sonnet_only());
        assert_eq!(flag(&items, ItemKind::Agent, "p"), (Some("haiku"), true));
    }

    #[test]
    fn nothing_is_off_when_every_model_is_on() {
        let f = Fixture::new();
        let home = f.roots.home.clone();
        f.agent(&home, "off-id", "model: claude-haiku-5-5\n");
        f.agent(&home, "off-alias", "model: haiku\n");
        let items = f.scan(&home, LibraryScope::Global, &EnabledModels::default().with_claude_aliases(aliases()));
        assert!(items.iter().all(|it| !it.model_off), "{items:?}");
    }

    #[test]
    fn a_scan_leaves_agent_files_untouched() {
        let f = Fixture::new();
        let home = f.roots.home.clone();
        let path = f.agent(&home, "off-alias", "model: haiku\n");
        let before = (fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap());
        let items = f.scan(&home, LibraryScope::Global, &sonnet_only());
        assert_eq!(flag(&items, ItemKind::Agent, "off-alias"), (Some("haiku"), true));
        assert_eq!((fs::read(&path).unwrap(), fs::metadata(&path).unwrap().modified().unwrap()), before);
    }
}
