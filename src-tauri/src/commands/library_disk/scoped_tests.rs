//! The four libraries (Claude / Codex × Global / a project) against one temp HOME, a separate
//! Codex home and two registered projects that hold same-named items. Every list, read and write
//! is checked against the bytes on disk, and a snapshot of the whole fixture proves that nothing
//! changed in another library.

use super::*;
use crate::import::apply::{import_files, FileDest, OnConflict, Pick, Status};
use crate::import::windsurf::Windsurf;
use crate::import::{Adapter, Dest, ImportKind, ScanContext, Scope};
use std::collections::BTreeMap;

struct Fx {
    dir: PathBuf,
    roots: Roots,
}

/// A valid Codex agent declaring `name`.
fn agent(name: &str) -> String {
    format!("name = \"{name}\"\ndescription = \"{name} agent\"\ndeveloper_instructions = \"Work.\"\n")
}

impl Fx {
    /// Same-named skills, commands / prompts and agents in every library, a Claude rule in each.
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("puppeteer-library-scoped-{}", uuid::Uuid::new_v4()));
        for d in ["home", "codex-home", "p1", "p2"] {
            fs::create_dir_all(dir.join(d)).unwrap();
        }
        let dir = fs::canonicalize(dir).unwrap();
        let home = dir.join("home");
        let app_data = home.join("Library/Application Support").join(format!("{APP_ID_PREFIX}.test"));
        let secret = SecretPaths::new(Some(&home), Some(&app_data));
        let roots = Roots { shared_prompts: None, shared_config: None, codex_host: None, claude_global: None, home, codex: dir.join("codex-home"), projects: vec![dir.join("p1"), dir.join("p2")], secret };
        let fx = Fx { dir, roots };
        let skill = |who: &str| format!("---\nname: review\ndescription: {who}\n---\nBody\n");
        fx.write("home/.claude/skills/review/SKILL.md", &skill("global claude"));
        fx.write("home/.agents/skills/review/SKILL.md", &skill("global codex"));
        fx.write("home/.claude/rules/style.md", "global claude\n");
        fx.write("home/.claude/commands/plan.md", "global claude\n");
        fx.write("codex-home/prompts/plan.md", "global codex\n");
        fx.write("home/.claude/agents/rev.md", "global claude\n");
        fx.write("codex-home/agents/rev.toml", &agent("rev-global"));
        // Codex's home is elsewhere: HOME's `.codex` is not its library.
        fx.write("home/.codex/prompts/stale.md", "not Codex's\n");
        for p in ["p1", "p2"] {
            fx.write(&format!("{p}/.claude/skills/review/SKILL.md"), &skill(&format!("{p} claude")));
            fx.write(&format!("{p}/.agents/skills/review/SKILL.md"), &skill(&format!("{p} codex")));
            fx.write(&format!("{p}/.agents/skills/review/scripts/run.sh"), &format!("{p} companion\n"));
            fx.write(&format!("{p}/.claude/rules/style.md"), &format!("{p} claude\n"));
            fx.write(&format!("{p}/.claude/commands/plan.md"), &format!("{p} claude\n"));
            fx.write(&format!("{p}/.codex/prompts/plan.md"), &format!("{p} codex\n"));
            fx.write(&format!("{p}/.claude/agents/rev.md"), &format!("{p} claude\n"));
            fx.write(&format!("{p}/.codex/agents/rev.toml"), &agent(&format!("rev-{p}")));
        }
        fx
    }

    fn path(&self, rel: &str) -> PathBuf {
        self.dir.join(rel)
    }

    fn write(&self, rel: &str, content: &str) -> PathBuf {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.path(rel)).unwrap()
    }

    /// A library's base and scope: `global`, or a project's folder name.
    fn at(&self, place: &str) -> (PathBuf, LibraryScope) {
        match place {
            "global" => (self.roots.home.clone(), LibraryScope::Global),
            p => (self.path(p), LibraryScope::Project),
        }
    }

    fn locate(&self, place: &str, engine: &str, rel: &str) -> Result<Located, String> {
        let (base, scope) = self.at(place);
        self.roots.parse_at(&base, scope, engine, &self.path(rel))
    }

    fn scan(&self, place: &str, engine: &str) -> Vec<LibraryItem> {
        let (base, scope) = self.at(place);
        scan_at(&base, scope, Some(engine), &self.roots)
    }

    fn trash(&self) -> impl Fn(&Path) -> Result<(), String> + '_ {
        move |p: &Path| {
            let bin = self.path("trash").join(uuid::Uuid::new_v4().to_string());
            fs::create_dir_all(&bin).unwrap();
            fs::rename(p, bin.join(p.file_name().unwrap())).map_err(|e| e.to_string())
        }
    }

    /// Every file and link outside the trash, with its bytes (a link: its target).
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        walkdir::WalkDir::new(&self.dir)
            .into_iter()
            .flatten()
            .filter(|e| !e.path().starts_with(self.path("trash")) && !e.file_type().is_dir())
            .map(|e| {
                let rel = e.path().strip_prefix(&self.dir).unwrap().to_str().unwrap()
                    .replace(std::path::MAIN_SEPARATOR, "/");
                let bytes = match fs::read_link(e.path()) {
                    Ok(target) => format!("link:{}", target.display()).into_bytes(),
                    Err(_) => fs::read(e.path()).unwrap(),
                };
                (rel, bytes)
            })
            .collect()
    }
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The paths whose bytes differ between two snapshots.
fn changed(before: &BTreeMap<String, Vec<u8>>, after: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut keys: Vec<&String> = before.keys().chain(after.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter().filter(|k| before.get(*k) != after.get(*k)).cloned().collect()
}

#[test]
fn each_library_lists_and_opens_only_its_own_items() {
    let fx = Fx::new();
    for (place, engine, folders) in [
        ("global", "claude", vec!["home/.claude/"]),
        ("global", "codex", vec!["home/.agents/", "codex-home/"]),
        ("p1", "claude", vec!["p1/.claude/"]),
        ("p1", "codex", vec!["p1/.agents/", "p1/.codex/"]),
        ("p2", "claude", vec!["p2/.claude/"]),
        ("p2", "codex", vec!["p2/.agents/", "p2/.codex/"]),
    ] {
        let items = fx.scan(place, engine);
        let kinds: Vec<_> = items.iter().map(|i| (i.kind, i.name.clone())).collect();
        let expected = match engine {
            "claude" => vec![
                (ItemKind::Skill, "review".to_string()),
                (ItemKind::Rule, "style".to_string()),
                (ItemKind::Command, "plan".to_string()),
                (ItemKind::Agent, "rev".to_string()),
            ],
            _ => vec![
                (ItemKind::Skill, "review".to_string()),
                (ItemKind::Command, "plan".to_string()),
                // A Codex agent is titled by its declared name.
                (ItemKind::Agent, format!("rev-{place}")),
            ],
        };
        assert_eq!(kinds, expected, "{place} {engine}");
        for it in &items {
            assert_eq!(it.engine, engine);
            assert!(it.error.is_none(), "{it:?}");
            let rel = Path::new(&it.path).strip_prefix(&fx.dir).unwrap();
            assert!(folders.iter().any(|f| rel.starts_with(f)), "{place} {engine}: {}", rel.display());
            let rel = rel.to_str().unwrap();
            let opened = read_at(&fx.locate(place, engine, rel).unwrap(), &fx.roots).unwrap();
            assert_eq!(opened.content, fx.read(rel));
        }
    }
    // Both engines when none is named (the composer's slash picker).
    assert_eq!(scan_at(&fx.path("p1"), LibraryScope::Project, None, &fx.roots).len(), 7);
}

#[test]
fn a_path_of_another_library_or_an_unsupported_kind_is_refused() {
    let fx = Fx::new();
    let refused = [
        ("p1", "claude", "p2/.claude/rules/style.md"),
        ("p1", "claude", "p1/.agents/skills/review/SKILL.md"),
        ("p1", "claude", "home/.claude/rules/style.md"),
        ("p1", "codex", "p1/.claude/rules/style.md"),
        ("p1", "codex", "p1/.codex/agents/rev.md"),
        ("p1", "codex", "codex-home/prompts/plan.md"),
        ("global", "claude", "p1/.claude/rules/style.md"),
        ("global", "claude", "codex-home/prompts/plan.md"),
        ("global", "codex", "home/.codex/prompts/stale.md"),
        ("global", "codex", "p1/.codex/prompts/plan.md"),
    ];
    for (place, engine, rel) in refused {
        assert!(fx.locate(place, engine, rel).is_err(), "{place} {engine} {rel}");
    }
    assert!(location::engine_name("gemini").is_err());
    // No rule file for Codex in either scope: nothing is created.
    for place in ["global", "p1"] {
        let (base, scope) = fx.at(place);
        assert!(create::create_at(&base, scope, ItemKind::Rule, "codex", "x", &fx.roots).is_err());
    }
    assert!(!fx.path("p1/.codex/rules").exists() && !fx.path("codex-home/rules").exists());
}

#[test]
fn create_and_edit_write_exactly_the_matrix_path() {
    let fx = Fx::new();
    let cases = [
        ("global", "claude", ItemKind::Skill, "home/.claude/skills/fresh/SKILL.md"),
        ("global", "claude", ItemKind::Rule, "home/.claude/rules/fresh.md"),
        ("global", "claude", ItemKind::Command, "home/.claude/commands/fresh.md"),
        ("global", "claude", ItemKind::Agent, "home/.claude/agents/fresh.md"),
        ("global", "codex", ItemKind::Skill, "codex-home/skills/fresh/SKILL.md"),
        ("global", "codex", ItemKind::Command, "codex-home/prompts/fresh.md"),
        ("global", "codex", ItemKind::Agent, "codex-home/agents/fresh.toml"),
        ("p1", "claude", ItemKind::Skill, "p1/.claude/skills/fresh/SKILL.md"),
        ("p1", "claude", ItemKind::Rule, "p1/.claude/rules/fresh.md"),
        ("p1", "claude", ItemKind::Command, "p1/.claude/commands/fresh.md"),
        ("p1", "claude", ItemKind::Agent, "p1/.claude/agents/fresh.md"),
        ("p2", "codex", ItemKind::Skill, "p2/.agents/skills/fresh/SKILL.md"),
        ("p2", "codex", ItemKind::Command, "p2/.codex/prompts/fresh.md"),
        ("p2", "codex", ItemKind::Agent, "p2/.codex/agents/fresh.toml"),
    ];
    for (place, engine, kind, rel) in cases {
        let (base, scope) = fx.at(place);
        let before = fx.snapshot();
        let it = create::create_at(&base, scope, kind, engine, "fresh", &fx.roots).unwrap();
        assert_eq!(Path::new(&it.path), fx.path(rel));
        assert!(it.error.is_none(), "{rel}: {:?}", it.error);
        assert_eq!(changed(&before, &fx.snapshot()), [rel]);

        let loc = fx.locate(place, engine, rel).unwrap();
        let opened = read_at(&loc, &fx.roots).unwrap();
        let edited = if rel.ends_with(".toml") { agent("edited") } else { format!("{}edited\n", opened.content) };
        let before = fx.snapshot();
        let saved = write_at(&loc, &edited, &opened.hash, &fx.roots).unwrap();
        assert_eq!((saved.content.as_str(), fx.read(rel)), (edited.as_str(), edited.clone()));
        assert_eq!(changed(&before, &fx.snapshot()), [rel]);
    }
}

#[test]
fn a_refused_save_keeps_the_old_bytes() {
    let fx = Fx::new();
    let rel = "p1/.codex/agents/rev.toml";
    let loc = fx.locate("p1", "codex", rel).unwrap();
    let opened = read_at(&loc, &fx.roots).unwrap();
    let missing = "name = \"x\"\ndescription = \"d\"\n".to_string();
    for bad in ["name = [".to_string(), missing, "name = \"x\"\ndescription = 1\ndeveloper_instructions = \"i\"\n".to_string()] {
        assert!(write_at(&loc, &bad, &opened.hash, &fx.roots).unwrap_err().contains("Codex agent"));
        assert_eq!(fx.read(rel), agent("rev-p1"));
    }
    // Over the prompt limit Puppeteer's Codex sidecar loads.
    let prompt = fx.locate("global", "codex", "codex-home/prompts/plan.md").unwrap();
    let hash_now = read_at(&prompt, &fx.roots).unwrap().hash;
    assert!(write_at(&prompt, &"x".repeat(codex::PROMPT_MAX_BYTES + 1), &hash_now, &fx.roots).is_err());
    assert_eq!(fx.read("codex-home/prompts/plan.md"), "global codex\n");
    // A stale buffer.
    fx.write(rel, &agent("theirs"));
    assert!(write_at(&loc, &agent("mine"), &opened.hash, &fx.roots).unwrap_err().starts_with(CONFLICT));
    assert_eq!(fx.read(rel), agent("theirs"));
}

#[test]
fn duplicate_goes_to_the_same_engines_global_folder_only() {
    let fx = Fx::new();
    let trash = fx.trash();
    // A same-named item of the other engine in Global is no conflict.
    fx.write("p1/.codex/prompts/only.md", "p1 only\n");
    fx.write("home/.claude/commands/only.md", "claude's\n");
    let cases = [
        ("p1/.codex/prompts/only.md", vec!["codex-home/prompts/only.md"]),
        ("p1/.codex/agents/rev.toml", vec!["codex-home/agents/rev.toml"]),
        ("p1/.agents/skills/review/SKILL.md", vec!["home/.agents/skills/review/SKILL.md", "home/.agents/skills/review/scripts/run.sh"]),
        ("p2/.claude/agents/rev.md", vec!["home/.claude/agents/rev.md"]),
    ];
    for (source, dests) in cases {
        let place = &source[..2];
        let engine = if source.contains("/.claude/") { "claude" } else { "codex" };
        let loc = fx.locate(place, engine, source).unwrap();
        let before = fx.snapshot();
        let exists = fs::symlink_metadata(fx.path(dests[0])).is_ok();
        if exists {
            assert!(duplicate_at(&loc, &fx.roots, false, &trash).unwrap_err().starts_with(EXISTS), "{source}");
            assert!(changed(&before, &fx.snapshot()).is_empty(), "{source}");
        }
        duplicate_at(&loc, &fx.roots, true, &trash).unwrap();
        let mut got = changed(&before, &fx.snapshot());
        got.sort();
        let mut want: Vec<String> = dests.iter().map(|d| d.to_string()).collect();
        want.sort();
        assert_eq!(got, want, "{source}");
        assert_eq!(fx.read(dests[0]), fx.read(source), "{source}");
    }
    assert_eq!(fx.read("home/.claude/commands/only.md"), "claude's\n");
    assert_eq!(fx.read("home/.agents/skills/review/scripts/run.sh"), "p1 companion\n");
}

#[test]
fn a_failed_overwrite_leaves_both_sides_intact() {
    let fx = Fx::new();
    let failing = |_: &Path| -> Result<(), String> { Err("trash refused".to_string()) };
    for (place, engine, source) in [("p1", "codex", "p1/.agents/skills/review/SKILL.md"), ("p2", "codex", "p2/.codex/agents/rev.toml")] {
        let before = fx.snapshot();
        let loc = fx.locate(place, engine, source).unwrap();
        assert!(duplicate_at(&loc, &fx.roots, true, &failing).unwrap_err().contains("trash refused"));
        assert!(changed(&before, &fx.snapshot()).is_empty(), "{source}");
    }
    // No staging folder is left behind.
    for dir in ["home/.agents/skills", "codex-home/agents"] {
        assert!(fs::read_dir(fx.path(dir)).unwrap().flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')));
    }
    // A copy that fails half way leaves the old entry too.
    let dest = fx.path("home/.agents/skills/review");
    let err = replace::install(&dest, Some(&dest), &fx.trash(), |new| {
        fs::create_dir(new).unwrap();
        Err("copy failed".to_string())
    });
    assert!(err.is_err());
    assert_eq!(fx.read("home/.agents/skills/review/SKILL.md"), "---\nname: review\ndescription: global codex\n---\nBody\n");
}

#[test]
fn delete_removes_only_the_named_entry() {
    let fx = Fx::new();
    let trash = fx.trash();
    for (place, engine, rel, gone) in [
        ("p1", "codex", "p1/.agents/skills/review/SKILL.md", vec!["p1/.agents/skills/review/SKILL.md", "p1/.agents/skills/review/scripts/run.sh"]),
        ("global", "codex", "codex-home/agents/rev.toml", vec!["codex-home/agents/rev.toml"]),
        ("p2", "claude", "p2/.claude/commands/plan.md", vec!["p2/.claude/commands/plan.md"]),
    ] {
        let before = fx.snapshot();
        delete_at(&fx.locate(place, engine, rel).unwrap(), &fx.roots, &trash).unwrap();
        assert_eq!(changed(&before, &fx.snapshot()), gone, "{rel}");
    }
}

#[cfg(unix)]
mod links {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn links_into_another_library_are_listed_but_never_edited() {
        let mut fx = Fx::new();
        // Codex's skill links to Claude's same-named one; a whole Codex folder aliases Claude's.
        symlink(fx.path("p1/.claude/skills/review"), fx.path("p1/.agents/skills/alias")).unwrap();
        fs::remove_dir_all(fx.path("p2/.agents/skills")).unwrap();
        symlink("../.claude/skills", fx.path("p2/.agents/skills")).unwrap();
        // Global into a project registered inside HOME; a project into one registered inside it.
        fx.write("home/code/p3/.claude/rules/style.md", "p3\n");
        fx.roots.projects.push(fx.path("home/code/p3"));
        symlink(fx.path("home/code/p3/.claude/rules/style.md"), fx.path("home/.claude/rules/proj.md")).unwrap();
        fx.write("p1/sub/notes.md", "sub\n");
        fx.roots.projects.push(fx.path("p1/sub"));
        symlink(fx.path("p1/sub/notes.md"), fx.path("p1/.claude/rules/sub.md")).unwrap();

        let before = fx.snapshot();
        for (place, engine, rel) in [
            ("p1", "codex", "p1/.agents/skills/alias/SKILL.md"),
            ("p2", "codex", "p2/.agents/skills/review/SKILL.md"),
            ("global", "claude", "home/.claude/rules/proj.md"),
            ("p1", "claude", "p1/.claude/rules/sub.md"),
        ] {
            let listed = fx.scan(place, engine).into_iter().find(|i| i.path == fx.path(rel).display().to_string()).unwrap();
            assert!(listed.error.as_deref().is_some_and(|e| e.contains("another engine's or project's")), "{rel}");
            let loc = fx.locate(place, engine, rel).unwrap();
            assert!(read_at(&loc, &fx.roots).is_err(), "{rel}");
            assert!(write_at(&loc, "x", &hash(b"x"), &fx.roots).is_err(), "{rel}");
        }
        let panic_trash = |p: &Path| -> Result<(), String> { panic!("trashed {}", p.display()) };
        // Nothing is copied out of another library, and nothing is deleted through a folder alias.
        assert!(duplicate_at(&fx.locate("p1", "codex", "p1/.agents/skills/alias/SKILL.md").unwrap(), &fx.roots, true, &panic_trash).is_err());
        assert!(delete_at(&fx.locate("p2", "codex", "p2/.agents/skills/review/SKILL.md").unwrap(), &fx.roots, &panic_trash).is_err());
        assert!(changed(&before, &fx.snapshot()).is_empty());

        // Deleting the link itself is fine: only the link goes.
        delete_at(&fx.locate("p1", "codex", "p1/.agents/skills/alias/SKILL.md").unwrap(), &fx.roots, &panic_trash).unwrap();
        assert_eq!(changed(&before, &fx.snapshot()), ["p1/.agents/skills/alias"]);
    }

    #[test]
    fn a_skill_with_a_nested_link_is_not_copied() {
        let fx = Fx::new();
        fx.write("outside/secret.txt", "SECRET");
        symlink(fx.path("outside/secret.txt"), fx.path("p1/.agents/skills/review/scripts/leak.txt")).unwrap();
        let before = fx.snapshot();
        let loc = fx.locate("p1", "codex", "p1/.agents/skills/review/SKILL.md").unwrap();
        assert!(duplicate_at(&loc, &fx.roots, true, &fx.trash()).is_err());
        assert!(changed(&before, &fx.snapshot()).is_empty());
    }
}

async fn memory_db() -> crate::db::Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

#[tokio::test]
async fn the_backend_resolves_the_selected_library_from_live_projects_only() {
    let fx = Fx::new();
    let db = memory_db().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('a', 'a', ?, 'c'), ('b', 'b', ?, 'c'), ('gone', 'g', ?, 'c')")
        .bind(fx.path("p1").display().to_string())
        .bind(fx.path("p2").display().to_string())
        .bind(fx.path("home").display().to_string())
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("UPDATE projects SET deleted_at = 'd' WHERE id = 'gone'").execute(&db).await.unwrap();
    let resolve = |scope, id: Option<&'static str>| {
        let (home, codex) = (fx.roots.home.clone(), fx.roots.codex.clone());
        let secret = SecretPaths::new(Some(&home), None);
        let db = db.clone();
        async move { location::roots_at(&db, home, codex, secret, scope, id).await }
    };
    for (scope, id) in [(LibraryScope::Global, Some("a")), (LibraryScope::Project, None), (LibraryScope::Project, Some("gone")), (LibraryScope::Project, Some("nope"))] {
        assert!(resolve(scope, id).await.is_err(), "{scope:?} {id:?}");
    }
    let (roots, base) = resolve(LibraryScope::Project, Some("b")).await.unwrap();
    assert_eq!(base, fx.path("p2"));
    assert_eq!(roots.projects, [fx.path("p1"), fx.path("p2")]);
    assert!(roots.parse_at(&base, LibraryScope::Project, "codex", &fx.path("p2/.codex/prompts/plan.md")).is_ok());
    assert!(roots.parse_at(&base, LibraryScope::Project, "codex", &fx.path("p1/.codex/prompts/plan.md")).is_err());
}

#[tokio::test]
async fn codex_imports_take_skill_folders_only_and_keep_the_old_one_on_failure() {
    let fx = Fx::new();
    let db = memory_db().await;
    fx.write("src/.windsurf/rules/style.md", "---\ntrigger: always_on\n---\nUse tabs.");
    fx.write("src/.windsurf/skills/review/SKILL.md", "---\nname: review\ndescription: imported\n---\nRead PDFs.");
    fx.write("src/.windsurf/skills/review/ref/forms.md", "forms");
    let ctx = ScanContext { library_root: fx.path("app-data") };
    fn failing(_: &Path) -> Result<(), String> {
        Err("trash refused".to_string())
    }
    let codex = FileDest {
        codex_global: None,
        base: fx.path("p1"),
        engine: "codex",
        foreign: fx.roots.foreign(&fx.path("p1"), LibraryScope::Project, "codex"),
        secret: SecretPaths::new(Some(&fx.roots.home), None),
        trash: &failing,
    };

    // The preview offers only the skill, flagged as taken by Codex's own `review`.
    let report = crate::import::scan(&db, &Windsurf, &fx.path("src"), Scope::Project, &ctx, Dest::Files(&codex)).await;
    let kinds: Vec<_> = report.candidates.iter().map(|c| (c.kind, c.exists)).collect();
    assert_eq!(kinds, [(ImportKind::Skill, true)]);

    let all = Windsurf.scan(&fx.path("src"), Scope::Project, &ctx).candidates;
    let id = |kind| all.iter().find(|c| c.kind == kind).unwrap().id.clone();
    let pick = |kind, on_conflict| Pick { id: id(kind), name: None, on_conflict };
    let before = fx.snapshot();
    // A direct call with a rule fails before anything changes; a failing overwrite keeps the old skill.
    let out = import_files(&codex, &all, &[pick(ImportKind::Rule, OnConflict::Rename), pick(ImportKind::Skill, OnConflict::Overwrite)]);
    assert!(out.iter().all(|o| o.status == Status::Failed), "{out:?}");
    assert!(changed(&before, &fx.snapshot()).is_empty());

    // Renamed beside it, the skill folder lands in Codex's project folder with its companion.
    let out = import_files(&codex, &all, &[pick(ImportKind::Skill, OnConflict::Rename)]);
    assert_eq!((out[0].status, out[0].name.as_deref()), (Status::Imported, Some("review-2")));
    assert_eq!(fx.read("p1/.agents/skills/review-2/ref/forms.md"), "forms");
    assert_eq!(
        changed(&before, &fx.snapshot()),
        ["p1/.agents/skills/review-2/SKILL.md", "p1/.agents/skills/review-2/ref/forms.md"]
    );
}

/// A host with no Codex home yet: New and Duplicate to Global make it, inside HOME part by part
/// or at a `CODEX_HOME` elsewhere.
#[test]
fn codex_global_create_and_copy_make_a_missing_codex_home() {
    for in_home in [false, true] {
        let mut fx = Fx::new();
        fs::remove_dir_all(&fx.roots.codex).unwrap();
        if in_home {
            fx.roots.codex = fx.path("home/.codex-fresh");
        }
        let (home, codex) = (fx.roots.home.clone(), fx.roots.codex.clone());
        let it = create::create_at(&home, LibraryScope::Global, ItemKind::Command, "codex", "fresh", &fx.roots).unwrap();
        assert_eq!(Path::new(&it.path), codex.join("prompts/fresh.md"));
        fs::remove_dir_all(&codex).unwrap();
        let it = create::create_at(&home, LibraryScope::Global, ItemKind::Agent, "codex", "fresh", &fx.roots).unwrap();
        assert_eq!((Path::new(&it.path), it.error.as_deref()), (codex.join("agents/fresh.toml").as_path(), None));
        fs::remove_dir_all(&codex).unwrap();
        let loc = fx.locate("p1", "codex", "p1/.codex/prompts/plan.md").unwrap();
        duplicate_at(&loc, &fx.roots, false, &fx.trash()).unwrap();
        assert_eq!(fs::read_to_string(codex.join("prompts/plan.md")).unwrap(), "p1 codex\n");
    }
}

/// `CODEX_HOME` outside HOME is no credential store to the guard: a Codex Global item still can't
/// lead to its login or anything else in that home.
#[cfg(unix)]
#[test]
fn a_codex_home_item_links_only_within_its_folder() {
    let fx = Fx::new();
    fx.write("codex-home/auth.json", "{\"token\": \"SECRET\"}");
    std::os::unix::fs::symlink(fx.path("codex-home/auth.json"), fx.path("codex-home/agents/leak.toml")).unwrap();
    std::os::unix::fs::symlink(fx.path("codex-home/auth.json"), fx.path("codex-home/prompts/leak.md")).unwrap();
    let before = fx.snapshot();
    for (rel, listed) in [("codex-home/agents/leak.toml", "leak"), ("codex-home/prompts/leak.md", "leak")] {
        let loc = fx.locate("global", "codex", rel).unwrap();
        let err = read_at(&loc, &fx.roots).unwrap_err();
        assert!(err.contains("Codex's home") && !err.contains("SECRET"), "{err}");
        assert!(write_at(&loc, "x", &hash(b"x"), &fx.roots).is_err());
        let row = fx.scan("global", "codex").into_iter().find(|i| i.path == fx.path(rel).display().to_string()).unwrap();
        assert!(row.error.is_some() && row.name == listed && !row.description.contains("SECRET"));
    }
    assert!(changed(&before, &fx.snapshot()).is_empty());
}

#[test]
fn global_items_are_not_copied_and_instruction_files_are_no_library_items() {
    let fx = Fx::new();
    let before = fx.snapshot();
    let global = fx.locate("global", "codex", "codex-home/prompts/plan.md").unwrap();
    assert!(duplicate_at(&global, &fx.roots, true, &fx.trash()).is_err());
    assert!(changed(&before, &fx.snapshot()).is_empty());
    // `library_write` resolves its path with `parse_at`: Memory files go through memory_* only.
    fx.write("p1/AGENTS.md", "a\n");
    fx.write("p1/CLAUDE.md", "c\n");
    for (place, rel) in [("p1", "p1/AGENTS.md"), ("p1", "p1/CLAUDE.md"), ("global", "home/.claude/CLAUDE.md"), ("global", "codex-home/AGENTS.md")] {
        for engine in ["claude", "codex"] {
            assert!(fx.locate(place, engine, rel).is_err(), "{place} {engine} {rel}");
        }
    }
}

#[tokio::test]
async fn codex_global_import_skips_overwrites_and_refuses_a_linked_destination() {
    let fx = Fx::new();
    let db = memory_db().await;
    fx.write("src/.windsurf/skills/review/SKILL.md", "---\nname: review\ndescription: imported\n---\nNew.");
    fx.write("src/.windsurf/skills/review/ref/forms.md", "forms");
    let ctx = ScanContext { library_root: fx.path("app-data") };
    let trash = fx.trash();
    let dest = |place: &str| {
        let (base, scope) = fx.at(place);
        FileDest {
            codex_global: None,
            foreign: fx.roots.foreign(&base, scope, "codex"),
            base,
            engine: "codex",
            secret: SecretPaths::new(Some(&fx.roots.home), None),
            trash: &trash,
        }
    };
    let all = Windsurf.scan(&fx.path("src"), Scope::Project, &ctx).candidates;
    let pick = |on_conflict| Pick { id: all.iter().find(|c| c.kind == ImportKind::Skill).unwrap().id.clone(), name: None, on_conflict };
    let global = dest("global");
    let report = crate::import::scan(&db, &Windsurf, &fx.path("src"), Scope::Project, &ctx, Dest::Files(&global)).await;
    assert_eq!(report.candidates.iter().map(|c| c.exists).collect::<Vec<_>>(), [true], "Codex's own Global `review` is the conflict");

    let before = fx.snapshot();
    let out = import_files(&global, &all, &[pick(OnConflict::Skip)]);
    assert_eq!(out[0].status, Status::Skipped);
    assert!(changed(&before, &fx.snapshot()).is_empty());
    let out = import_files(&global, &all, &[pick(OnConflict::Overwrite)]);
    assert_eq!(out[0].status, Status::Imported, "{out:?}");
    assert_eq!(changed(&before, &fx.snapshot()), ["home/.agents/skills/review/SKILL.md", "home/.agents/skills/review/ref/forms.md"]);
    assert!(fx.read("home/.agents/skills/review/SKILL.md").ends_with("New."));
    assert!(fx.read("home/.claude/skills/review/SKILL.md").contains("global claude"));

    // Codex's skill folder of p2 is Claude's, linked: nothing is written through it.
    #[cfg(unix)]
    {
        fs::remove_dir_all(fx.path("p2/.agents/skills")).unwrap();
        std::os::unix::fs::symlink("../.claude/skills", fx.path("p2/.agents/skills")).unwrap();
        let before = fx.snapshot();
        let out = import_files(&dest("p2"), &all, &[pick(OnConflict::Rename)]);
        assert_eq!(out[0].status, Status::Failed, "{out:?}");
        assert!(out[0].message.as_deref().is_some_and(|m| m.contains("another engine's or project's library")));
        assert!(changed(&before, &fx.snapshot()).is_empty());
    }
}

mod more;

#[tokio::test]
async fn claude_global_copies_into_the_selected_codex_home_and_preserves_existing_items() {
    let fx = Fx::new();
    let db = memory_db().await;
    let account_home = fx.path("codex-home");
    sqlx::query("INSERT INTO codex_accounts (id, label, home_dir, is_default, created_at) VALUES ('a', 'A', ?, 1, 'now'), ('b', 'B', ?, 0, 'now')")
        .bind(account_home.to_str().unwrap()).bind(fx.path("second-codex-home").to_str().unwrap()).execute(&db).await.unwrap();
    let chosen = crate::commands::codex_accounts::library_home(&db, "a").await.unwrap();
    assert_eq!(crate::commands::codex_accounts::resolve_runtime_account_with(&db, None, Some("a"), None).await.unwrap().unwrap().home_dir, chosen.to_str().unwrap());
    let skill = "---\nname: ship\ndescription: Release helper\ndisable-model-invocation: true\n---\nRead references/checks.md.\n";
    fx.write("home/.claude/skills/ship/SKILL.md", skill);
    fx.write("home/.claude/skills/ship/references/checks.md", "companion\n");
    let script = fx.write("home/.claude/skills/ship/scripts/run.sh", "#!/bin/sh\nprintf fixture");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    }
    fx.write("home/.claude/skills/invalid/SKILL.md", "---\ndescription: Missing a name\n---\nBody.");
    fx.write("home/.claude/agents/shipper.md", "---\nname: shipper\ndescription: Release reviewer\nmodel: inherit\neffort: low\n---\nReview the release.");
    fx.write("home/.claude/settings.json", r#"{"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"echo harmless","timeout":2}]}]}}"#);
    fx.write("home/.claude/commands/ship.md", "---\nargument-hint: '<branch>'\n---\nShip $0 ($ARGUMENTS[1]); raw: $ARGUMENTS\n");
    fx.write("home/.claude/commands/shell.md", "Run !`echo fixture`");
    fx.write("home/.claude/commands/init.md", "Reserved command");
    fx.write("home/.claude/commands/agent.md", "---\ncontext: fork\n---\nRun in an agent.");
    fx.write("p1/.claude/commands/project-only.md", "project command");
    fx.write("p1/.claude/skills/project-only/SKILL.md", skill);
    fx.write("codex-home/skills/.system/builtin/SKILL.md", skill);

    let source = || crate::import::claude_global::scan(
        &fx.roots.home, &ScanContext { library_root: fx.path("legacy-library") }, &fx.roots.projects,
    );
    let report = source();
    assert_eq!(report.problems.iter().filter_map(|p| p.item.as_deref()).collect::<Vec<_>>(), ["invalid", "agent", "init", "shell", "rev"]);
    assert!(report.candidates.iter().all(|c| c.name != "project-only"));
    let (roots, base) = location::roots_at(&db, fx.roots.home.clone(), chosen, fx.roots.secret.clone(), LibraryScope::Global, None).await.unwrap();
    let dest = FileDest { base, engine: "codex", foreign: vec![], secret: roots.secret.clone(), codex_global: Some(roots), trash: &fx.trash() };
    let picks = report.candidates.iter().map(|c| Pick { id: c.id.clone(), name: None, on_conflict: OnConflict::Skip }).collect::<Vec<_>>();
    let outcomes = import_files(&dest, &report.candidates, &picks);
    assert_eq!(outcomes.iter().filter(|o| o.status == Status::Imported).count(), 5, "{outcomes:?}");
    assert_eq!(fx.read("codex-home/skills/ship/references/checks.md"), "companion\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(fx.path("codex-home/skills/ship/scripts/run.sh")).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
    assert!(fx.read("codex-home/prompts/ship.md").contains("argument-style: claude\n"));
    assert!(fx.read("codex-home/skills/ship/agents/openai.yaml").contains("allow_implicit_invocation: false"));
    assert!(fx.read("codex-home/agents/shipper.toml").contains("model_reasoning_effort = \"low\""));
    assert!(fx.read("codex-home/AGENTS.md").contains("global claude"));
    assert!(fx.read("codex-home/hooks.json").contains("echo harmless"));
    let rows = fx.scan("global", "codex");
    assert!(rows.iter().any(|r| r.name == "ship" && r.kind == ItemKind::Skill && r.path.contains("codex-home")));
    assert!(rows.iter().any(|r| r.name == "review" && r.kind == ItemKind::Skill && r.path.contains(".agents")));
    assert!(!rows.iter().any(|r| matches!(r.name.as_str(), "builtin" | "project-only")));
    let loc = fx.locate("global", "codex", "codex-home/skills/ship/SKILL.md").unwrap();
    let old = read_at(&loc, &fx.roots).unwrap();
    let edited = old.content.replace("Read references/checks.md.", "Codex edit");
    write_at(&loc, &edited, &old.hash, &fx.roots).unwrap();
    assert!(import_files(&dest, &source().candidates, &picks).iter().all(|o| o.status == Status::Skipped));
    assert_eq!(fx.read("home/.claude/skills/ship/SKILL.md"), skill);
    assert_eq!(read_at(&loc, &fx.roots).unwrap().content, edited);
    let second = crate::commands::codex_accounts::library_home(&db, "b").await.unwrap();
    let (other, base) = location::roots_at(&db, fx.roots.home.clone(), second, fx.roots.secret.clone(), LibraryScope::Global, None).await.unwrap();
    assert!(other.parse_at(&base, LibraryScope::Global, "codex", Path::new(&old.path)).is_err());
}

#[test]
fn codex_global_marks_disabled_items_from_the_effective_config() {
    let fx = Fx::new();
    let file = fx.path("home/.agents/skills/review/SKILL.md");
    fx.write("codex-home/config.toml", &format!("[[skills.config]]\npath = {:?}\nenabled = false\n", file));
    let nested = fx.write("codex-home/skills/nested/outer/SKILL.md", "---\nname: declared\ndescription: Nested skill\n---\nDo work.");
    let rows = fx.scan("global", "codex");
    assert!(rows.iter().find(|item| item.path == file.to_str().unwrap()).unwrap().warning.is_some());
    assert_eq!(rows.iter().find(|item| item.path == nested.to_str().unwrap()).unwrap().name, "declared");
    let found = fx.locate("global", "codex", "codex-home/skills/nested/outer/SKILL.md").unwrap();
    assert!(read_at(&found, &fx.roots).unwrap().content.ends_with("Do work."));
    assert!(fx.roots.codex_skill_conflict("declared", None));
    fx.write("codex-home/config.toml", "");
    assert!(fx.scan("global", "codex").iter().find(|item| item.path == file.to_str().unwrap()).unwrap().warning.is_none());
}

#[tokio::test]
async fn codex_import_overwrite_is_bound_to_the_previewed_file() {
    use crate::import::apply::{import_files_with_approval, overwrite_token};
    let fx = Fx::new();
    let db = memory_db().await;
    fx.write("home/.claude/commands/plan.md", "Claude plan $0");
    let source = crate::import::claude_global::scan(&fx.roots.home, &ScanContext { library_root: fx.path("legacy") }, &[]);
    let candidate = source.candidates.iter().find(|c| c.kind == ImportKind::Command && c.name == "plan").unwrap();
    let (roots, base) = location::roots_at(&db, fx.roots.home.clone(), fx.roots.codex.clone(), fx.roots.secret.clone(), LibraryScope::Global, None).await.unwrap();
    let dest = FileDest { base, engine: "codex", foreign: vec![], secret: roots.secret.clone(), codex_global: Some(roots), trash: &fx.trash() };
    let token = overwrite_token(&dest, candidate.kind, &candidate.name).unwrap();
    let approval = std::collections::HashMap::from([(candidate.id.clone(), token)]);
    let replace = |name| Pick { id: candidate.id.clone(), name, on_conflict: OnConflict::Overwrite };
    fx.write("codex-home/prompts/other.md", "Other Codex prompt");
    let denied = import_files_with_approval(&dest, &source.candidates, &[replace(Some("other".into()))], &approval);
    assert_eq!(denied[0].status, Status::Failed);
    assert_eq!(fx.read("codex-home/prompts/other.md"), "Other Codex prompt");
    fx.write("codex-home/prompts/plan.md", "Codex edited after scan");
    let stale = import_files_with_approval(&dest, &source.candidates, &[replace(None)], &approval);
    assert_eq!(stale[0].status, Status::Failed);
    assert_eq!(fx.read("codex-home/prompts/plan.md"), "Codex edited after scan");
    let fresh = [(candidate.id.clone(), overwrite_token(&dest, candidate.kind, &candidate.name).unwrap())].into();
    let confirmed = import_files_with_approval(&dest, &source.candidates, &[replace(None)], &fresh);
    assert_eq!(confirmed[0].status, Status::Imported, "{confirmed:?}");
    assert!(fx.read("codex-home/prompts/plan.md").ends_with("Claude plan $0"));
    assert_eq!(fx.read("home/.claude/commands/plan.md"), "Claude plan $0");
}
