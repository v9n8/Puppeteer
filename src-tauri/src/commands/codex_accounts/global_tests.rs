//! Links an account home keeps or drops when global Codex entries go away.
// Unix-only: the tests build links with `std::os::unix::fs::symlink`.
#![cfg(unix)]
use super::*;
use std::fs;

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("puppeteer_codex_global_{}_{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn gone(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err()
}

#[test]
fn home_drops_links_to_deleted_global_entries_only() {
    let root = scratch("drop");
    let global = root.join("global");
    let home = root.join("acct");
    for dir in ["skills/gone", "skills/live", "agents", "rules"] {
        fs::create_dir_all(global.join(dir)).unwrap();
    }
    fs::write(global.join("skills/live/SKILL.md"), "live").unwrap();
    for file in ["agents/gone.toml", "agents/kept.toml", "rules/gone.rules"] {
        fs::write(global.join(file), file).unwrap();
    }
    prepare_home(&home, Some(&global)).unwrap();
    assert_eq!(fs::read_link(home.join("skills/gone")).unwrap(), global.join("skills/gone"));

    fs::remove_dir_all(global.join("skills/gone")).unwrap();
    fs::remove_file(global.join("agents/gone.toml")).unwrap();
    fs::remove_file(global.join("rules/gone.rules")).unwrap();
    prepare_home(&home, Some(&global)).unwrap();

    for stale in ["skills/gone", "agents/gone.toml", "rules/gone.rules"] {
        assert!(gone(&home.join(stale)), "{stale}");
    }
    assert_eq!(fs::read_link(home.join("skills/live")).unwrap(), global.join("skills/live"));
    assert_eq!(fs::read_link(home.join("agents/kept.toml")).unwrap(), global.join("agents/kept.toml"));
    assert_eq!(fs::read_to_string(global.join("skills/live/SKILL.md")).unwrap(), "live");
    assert_eq!(fs::read_to_string(global.join("agents/kept.toml")).unwrap(), "agents/kept.toml");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn home_keeps_real_entries_and_user_links() {
    let root = scratch("keep");
    let global = root.join("global");
    let home = root.join("acct");
    let elsewhere = root.join("elsewhere");
    for dir in [global.join("skills"), home.join("skills/.system"), home.join("rules"), home.join("agents"), elsewhere.clone()] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(global.join("AGENTS.md"), "global agents").unwrap();
    fs::write(home.join("skills/.system/SKILL.md"), "system").unwrap();
    fs::write(home.join("rules/puppeteer-keychain.rules"), "# keychain").unwrap();
    fs::write(home.join("agents/own.toml"), "own").unwrap();
    fs::write(elsewhere.join("y"), "y").unwrap();
    let user_links = [
        ("skills/mine", elsewhere.join("x")),
        ("skills/mine2", elsewhere.join("y")),
        ("skills/odd", global.join("skills/other")),
    ];
    for (link, target) in &user_links {
        std::os::unix::fs::symlink(target, home.join(link)).unwrap();
    }

    prepare_home(&home, Some(&global)).unwrap();

    assert_eq!(fs::read_to_string(home.join("skills/.system/SKILL.md")).unwrap(), "system");
    assert!(!home.join("skills/.system").is_symlink());
    assert_eq!(fs::read_to_string(home.join("rules/puppeteer-keychain.rules")).unwrap(), "# keychain");
    assert_eq!(fs::read_to_string(home.join("agents/own.toml")).unwrap(), "own");
    for (link, target) in &user_links {
        assert_eq!(&fs::read_link(home.join(link)).unwrap(), target, "{link}");
    }
    assert_eq!(fs::read_to_string(global.join("AGENTS.md")).unwrap(), "global agents");
    assert_eq!(fs::read_to_string(elsewhere.join("y")).unwrap(), "y");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn home_relinks_a_recreated_global_entry() {
    let root = scratch("relink");
    let global = root.join("global");
    let home = root.join("acct");
    fs::create_dir_all(global.join("skills/gone")).unwrap();
    prepare_home(&home, Some(&global)).unwrap();
    fs::remove_dir_all(global.join("skills/gone")).unwrap();
    prepare_home(&home, Some(&global)).unwrap();
    assert!(gone(&home.join("skills/gone")));

    fs::create_dir_all(global.join("skills/gone")).unwrap();
    prepare_home(&home, Some(&global)).unwrap();
    assert_eq!(fs::read_link(home.join("skills/gone")).unwrap(), global.join("skills/gone"));
    assert!(home.join("skills/gone").is_dir(), "the link resolves");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn home_drops_stale_top_level_shared_links() {
    let root = scratch("top");
    let global = root.join("global");
    let home = root.join("acct");
    let own = root.join("acct_own");
    let files = ["AGENTS.md", "AGENTS.override.md", "config.toml", "hooks.json"];
    fs::create_dir_all(global.join("prompts")).unwrap();
    for file in files {
        fs::write(global.join(file), file).unwrap();
    }
    fs::create_dir_all(&own).unwrap();
    fs::write(own.join("config.toml"), "mine").unwrap();
    prepare_home(&home, Some(&global)).unwrap();
    prepare_home(&own, Some(&global)).unwrap();
    for name in files.iter().chain(&["prompts"]) {
        assert_eq!(fs::read_link(home.join(name)).unwrap(), global.join(name), "{name}");
    }

    fs::remove_dir_all(global.join("prompts")).unwrap();
    for file in files {
        fs::remove_file(global.join(file)).unwrap();
    }
    prepare_home(&home, Some(&global)).unwrap();
    prepare_home(&own, Some(&global)).unwrap();

    for name in files.iter().chain(&["prompts"]) {
        assert!(gone(&home.join(name)), "{name}");
    }
    assert_eq!(fs::read_to_string(own.join("config.toml")).unwrap(), "mine");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn home_skips_a_linked_shared_folder() {
    let root = scratch("linked_folder");
    let global = root.join("global");
    let home = root.join("acct");
    let user_skills = root.join("user_skills");
    fs::create_dir_all(global.join("skills")).unwrap();
    fs::create_dir_all(&user_skills).unwrap();
    fs::create_dir_all(&home).unwrap();
    std::os::unix::fs::symlink(&user_skills, home.join("skills")).unwrap();
    std::os::unix::fs::symlink(global.join("skills/gone"), user_skills.join("gone")).unwrap();

    prepare_home(&home, Some(&global)).unwrap();

    assert_eq!(fs::read_link(home.join("skills")).unwrap(), user_skills);
    assert_eq!(fs::read_link(user_skills.join("gone")).unwrap(), global.join("skills/gone"));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn home_keeps_going_when_a_stale_link_cannot_be_removed() {
    use std::os::unix::fs::PermissionsExt;
    let root = scratch("readonly");
    let global = root.join("global");
    let home = root.join("acct");
    fs::create_dir_all(global.join("skills/gone")).unwrap();
    fs::create_dir_all(global.join("agents")).unwrap();
    fs::write(global.join("agents/gone.toml"), "gone").unwrap();
    prepare_home(&home, Some(&global)).unwrap();
    fs::remove_dir_all(global.join("skills/gone")).unwrap();
    fs::remove_file(global.join("agents/gone.toml")).unwrap();

    let skills = home.join("skills");
    fs::set_permissions(&skills, fs::Permissions::from_mode(0o500)).unwrap();
    // Root ignores the mode, so the failure can't be staged there.
    if fs::write(skills.join("probe"), "").is_ok() {
        fs::set_permissions(&skills, fs::Permissions::from_mode(0o700)).unwrap();
        let _ = fs::remove_dir_all(&root);
        return;
    }
    let result = prepare_home(&home, Some(&global));
    fs::set_permissions(&skills, fs::Permissions::from_mode(0o700)).unwrap();

    assert_eq!(result, Ok(()));
    assert_eq!(fs::read_link(skills.join("gone")).unwrap(), global.join("skills/gone"));
    assert!(gone(&home.join("agents/gone.toml")));
    let _ = fs::remove_dir_all(&root);
}
