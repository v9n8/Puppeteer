//! Review round: a project registered around a library folder, folders checked before they are
//! made, invalid Codex agents that still open, and Codex prompt names the sidecar can call.

use super::*;

/// `~/.claude` kept in git and registered, a skill repo registered inside it, Codex's home
/// registered: the library folders themselves are not "another project".
#[test]
fn a_project_registered_around_a_library_folder_is_that_folders_own() {
    let mut fx = Fx::new();
    for p in ["home/.claude", "home/.claude/skills/review", "codex-home"] {
        fx.roots.projects.push(fx.path(p));
    }
    for (place, engine) in [("global", "claude"), ("global", "codex")] {
        assert!(fx.scan(place, engine).iter().all(|i| i.error.is_none()), "{place} {engine}");
    }
    for (engine, rel) in [("claude", "home/.claude/skills/review/SKILL.md"), ("claude", "home/.claude/rules/style.md"), ("codex", "codex-home/prompts/plan.md")] {
        let loc = fx.locate("global", engine, rel).unwrap();
        let opened = read_at(&loc, &fx.roots).unwrap();
        write_at(&loc, "edited\n", &opened.hash, &fx.roots).unwrap();
        assert_eq!(fx.read(rel), "edited\n");
    }
    let home = fx.roots.home.clone();
    create::create_at(&home, LibraryScope::Global, ItemKind::Agent, "claude", "fresh", &fx.roots).unwrap();
    delete_at(&fx.locate("global", "claude", "home/.claude/agents/fresh.md").unwrap(), &fx.roots, &fx.trash()).unwrap();
    assert!(!fx.path("home/.claude/agents/fresh.md").exists());
}

/// `~/.claude` linked into a registered dotfiles project stays another project's library.
#[cfg(unix)]
#[test]
fn a_library_folder_linked_into_a_registered_project_stays_refused() {
    let mut fx = Fx::new();
    fs::create_dir_all(fx.path("home/dotfiles")).unwrap();
    fs::rename(fx.path("home/.claude"), fx.path("home/dotfiles/.claude")).unwrap();
    std::os::unix::fs::symlink(fx.path("home/dotfiles/.claude"), fx.path("home/.claude")).unwrap();
    fx.roots.projects.push(fx.path("home/dotfiles"));
    let before = fx.snapshot();
    assert!(fx.scan("global", "claude").iter().all(|i| i.error.is_some()));
    let loc = fx.locate("global", "claude", "home/.claude/rules/style.md").unwrap();
    assert!(read_at(&loc, &fx.roots).is_err() && write_at(&loc, "x", &hash(b"x"), &fx.roots).is_err());
    let home = fx.roots.home.clone();
    assert!(create::create_at(&home, LibraryScope::Global, ItemKind::Rule, "claude", "fresh", &fx.roots).is_err());
    assert!(changed(&before, &fx.snapshot()).is_empty());
}

/// Codex's `.agents` linked to Claude's `.claude`: create and import are refused before any folder
/// is made in Claude's library.
#[cfg(unix)]
#[tokio::test]
async fn nothing_is_made_in_another_library_before_the_refusal() {
    let fx = Fx::new();
    fs::remove_dir_all(fx.path("p1/.agents")).unwrap();
    fs::remove_dir_all(fx.path("p1/.claude/skills")).unwrap();
    std::os::unix::fs::symlink(".claude", fx.path("p1/.agents")).unwrap();
    let base = fx.path("p1");
    let err = create::create_at(&base, LibraryScope::Project, ItemKind::Skill, "codex", "fresh", &fx.roots).unwrap_err();
    assert!(err.contains("another engine's or project's library"), "{err}");
    assert!(!fx.path("p1/.claude/skills").exists(), "no folder made in Claude's library");

    fx.write("src/.windsurf/skills/pdf/SKILL.md", "---\nname: pdf\ndescription: d\n---\nx");
    let ctx = ScanContext { library_root: fx.path("app-data") };
    let all = Windsurf.scan(&fx.path("src"), Scope::Project, &ctx).candidates;
    let trash = fx.trash();
    let dest = FileDest {
        codex_global: None,
        foreign: fx.roots.foreign(&base, LibraryScope::Project, "codex"),
        base: base.clone(),
        engine: "codex",
        secret: SecretPaths::new(Some(&fx.roots.home), None),
        trash: &trash,
    };
    let out = import_files(&dest, &all, &[Pick { id: all[0].id.clone(), name: None, on_conflict: OnConflict::Skip }]);
    assert_eq!(out[0].status, Status::Failed, "{out:?}");
    assert!(!fx.path("p1/.claude/skills").exists());
}

/// An invalid Codex agent is listed with a warning, opens, and can be fixed or deleted; only a save
/// of an invalid agent is refused.
#[test]
fn an_invalid_codex_agent_still_opens_and_can_be_fixed_or_deleted() {
    let fx = Fx::new();
    let rel = "p1/.codex/agents/bad.toml";
    fx.write(rel, "name = \"bad\"\ndeveloper_instructions = \"x\"\n");
    let row = fx.scan("p1", "codex").into_iter().find(|i| i.path == fx.path(rel).display().to_string()).unwrap();
    assert!(row.error.is_none() && row.hash.is_some(), "{row:?}");
    assert!(row.warning.as_deref().is_some_and(|w| w.contains("description")));
    assert_eq!(row.name, "bad");
    let loc = fx.locate("p1", "codex", rel).unwrap();
    let opened = read_at(&loc, &fx.roots).unwrap();
    assert!(write_at(&loc, "name = \"bad\"\n", &opened.hash, &fx.roots).is_err());
    write_at(&loc, &agent("fixed"), &opened.hash, &fx.roots).unwrap();
    let row = fx.scan("p1", "codex").into_iter().find(|i| i.path == fx.path(rel).display().to_string()).unwrap();
    assert_eq!((row.name.as_str(), row.warning), ("fixed", None));
    fx.write(rel, "not toml [");
    delete_at(&loc, &fx.roots, &fx.trash()).unwrap();
    assert!(!fx.path(rel).exists());
}

#[test]
fn a_codex_prompt_gets_a_name_the_sidecar_can_call() {
    let fx = Fx::new();
    let base = fx.path("p1");
    let before = fx.snapshot();
    for bad in ["my plan", "kế-hoạch", "-x"] {
        assert!(create::create_at(&base, LibraryScope::Project, ItemKind::Command, "codex", bad, &fx.roots).is_err(), "{bad}");
    }
    assert!(changed(&before, &fx.snapshot()).is_empty());
    let colon = create::create_at(&base, LibraryScope::Project, ItemKind::Command, "codex", "v2.fix:all-now_x", &fx.roots);
    if cfg!(windows) {
        assert!(colon.unwrap_err().contains("Windows file name"));
        assert!(changed(&before, &fx.snapshot()).is_empty());
    } else {
        colon.unwrap();
    }
    create::create_at(&base, LibraryScope::Project, ItemKind::Command, "codex", "v2.fix-all_now", &fx.roots).unwrap();
    // Claude commands and Codex skills keep the Library's own name rule.
    create::create_at(&base, LibraryScope::Project, ItemKind::Command, "claude", "my plan", &fx.roots).unwrap();
    create::create_at(&base, LibraryScope::Project, ItemKind::Skill, "codex", "my skill", &fx.roots).unwrap();
}

/// Inside a registered `~/.claude`, one item linking into another registered project, or into a
/// skill repo registered inside it, is still refused; nothing changes.
#[cfg(unix)]
#[test]
fn inside_a_registered_library_folder_a_link_into_another_project_is_refused() {
    let mut fx = Fx::new();
    fx.write("home/code/p3/rules/shared.md", "p3\n");
    for p in ["home/.claude", "home/.claude/skills/review", "home/code/p3"] {
        fx.roots.projects.push(fx.path(p));
    }
    std::os::unix::fs::symlink(fx.path("home/code/p3/rules/shared.md"), fx.path("home/.claude/rules/p3.md")).unwrap();
    std::os::unix::fs::symlink(fx.path("home/.claude/skills/review/SKILL.md"), fx.path("home/.claude/rules/repo.md")).unwrap();
    let before = fx.snapshot();
    for rel in ["home/.claude/rules/p3.md", "home/.claude/rules/repo.md"] {
        let row = fx.scan("global", "claude").into_iter().find(|i| i.path == fx.path(rel).display().to_string()).unwrap();
        assert!(row.error.as_deref().is_some_and(|e| e.contains("another engine's or project's")), "{rel}: {row:?}");
        let loc = fx.locate("global", "claude", rel).unwrap();
        assert!(read_at(&loc, &fx.roots).is_err(), "{rel}");
        assert!(write_at(&loc, "x", &hash(b"x"), &fx.roots).is_err(), "{rel}");
    }
    // The folder's own items stay usable.
    assert!(read_at(&fx.locate("global", "claude", "home/.claude/rules/style.md").unwrap(), &fx.roots).is_ok());
    assert!(read_at(&fx.locate("global", "claude", "home/.claude/skills/review/SKILL.md").unwrap(), &fx.roots).is_ok());
    assert!(changed(&before, &fx.snapshot()).is_empty());
}

/// A Codex home inside HOME, registered as a project: its own prompts and agents work, a link out
/// of their folder (into another project, or elsewhere in the Codex home) is still refused.
#[cfg(unix)]
#[test]
fn a_registered_codex_home_inside_home_keeps_its_items_and_refuses_links_out() {
    let mut fx = Fx::new();
    fx.roots.codex = fx.path("home/.codex-home");
    fx.write("home/.codex-home/prompts/plan.md", "codex\n");
    fx.write("home/.codex-home/agents/rev.toml", &agent("rev"));
    fx.write("home/.codex-home/auth.json", "{\"token\": \"SECRET\"}");
    fx.write("home/code/p3/x.md", "p3\n");
    for p in ["home/.codex-home", "home/code/p3"] {
        fx.roots.projects.push(fx.path(p));
    }
    for rel in ["home/.codex-home/prompts/plan.md", "home/.codex-home/agents/rev.toml"] {
        let loc = fx.locate("global", "codex", rel).unwrap();
        let opened = read_at(&loc, &fx.roots).unwrap();
        let edited = if rel.ends_with(".toml") { agent("edited") } else { "edited\n".to_string() };
        write_at(&loc, &edited, &opened.hash, &fx.roots).unwrap();
        assert_eq!(fx.read(rel), edited);
    }
    let home = fx.roots.home.clone();
    create::create_at(&home, LibraryScope::Global, ItemKind::Command, "codex", "fresh", &fx.roots).unwrap();
    assert!(fx.path("home/.codex-home/prompts/fresh.md").is_file());

    std::os::unix::fs::symlink(fx.path("home/code/p3/x.md"), fx.path("home/.codex-home/prompts/p3.md")).unwrap();
    std::os::unix::fs::symlink(fx.path("home/.codex-home/auth.json"), fx.path("home/.codex-home/prompts/auth.md")).unwrap();
    let before = fx.snapshot();
    for rel in ["home/.codex-home/prompts/p3.md", "home/.codex-home/prompts/auth.md"] {
        let loc = fx.locate("global", "codex", rel).unwrap();
        let err = read_at(&loc, &fx.roots).unwrap_err();
        assert!(!err.contains("SECRET"), "{err}");
        assert!(write_at(&loc, "x", &hash(b"x"), &fx.roots).is_err(), "{rel}");
    }
    assert!(changed(&before, &fx.snapshot()).is_empty());
}
