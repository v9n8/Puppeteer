use super::super::accounts::Labels;
use super::super::{FORMAT, VERSION};
use super::*;
use crate::secrets::McpSecrets;
use serde_json::json;

const HERE: &str = "/Users/b";

/// A backup with one entry of every selectable section, exported from `home`. `tag` changes
/// every machine-only field (ids, timestamps) the way two machines differ.
fn sample(home: &str, tag: &str) -> Value {
    let app = format!("{home}/app");
    let id = |what: &str| format!("{what}-{tag}");
    let at = format!("2026-0{}-01T00:00:00Z", if tag == "L" { 1 } else { 2 });
    json!({
        "format": FORMAT, "version": VERSION, "exported_at": at, "home_dir": home,
        "settings": { "default_engine": "claude" },
        "skills": [{ "id": id("s"), "name": "Writer", "description": "d", "target": "both",
            "files": [{ "path": "SKILL.md", "data": "aGk=" }, { "path": "a/b.md", "data": "eA==" }] }],
        "rules": [{ "id": id("r"), "name": "Style", "description": "d", "target": "both", "content": "one\ntwo\n" }],
        "skill_groups": [{ "name": "Docs", "members": ["Writer"] }],
        "rule_groups": [{ "name": "Base", "members": ["Style"] }],
        "agents": [{ "id": id("a"), "name": "Planner", "description": "d", "content": "x" }],
        "commands": [{ "id": id("c"), "name": "ship", "description": "d", "content": "y" }],
        "mcp_servers": [{ "id": id("m"), "name": "fs", "description": "", "transport": "stdio", "command": "npx",
            "args": [], "url": null, "env_keys": ["TOKEN"], "header_keys": [], "enabled": true, "created_at": at }],
        "vps_servers": [{ "id": id("v"), "label": "box", "host": "h", "port": 22, "username": "u",
            "auth_method": "key", "private_key_path": "~/.ssh/id", "managed_key": false }],
        "github_accounts": [{ "id": id("gh"), "label": "gh" }],
        "gitlab_accounts": [{ "id": id("gl"), "label": "gl" }],
        "aws_accounts": [{ "id": id("aws"), "label": "aws", "auth_method": "profile", "region": "us-east-1" }],
        "azure_accounts": [{ "id": id("az"), "label": "Prod" }],
        "google_accounts": [{ "id": id("g"), "label": "g" }],
        "claude_accounts": [{ "id": id("cl"), "label": "Claude Work" }],
        "codex_accounts": [{ "id": id("cx"), "label": "Codex Work" }],
        "notes": [{ "id": "n1", "title": "Todo", "content": "body", "position": 0,
            "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-05T00:00:00Z",
            "project": { "name": "app", "path": app } }],
        "slack_threads": [{ "id": id("t"), "title": "Thread", "position": 0, "created_at": at, "updated_at": at,
            "channel_id": "C1", "thread_ts": "1.0", "project": { "name": "app", "path": app } }],
        "projects": [{ "id": id("p"), "name": "app", "path": app, "default_engine": "claude", "created_at": at,
            "skills": [{ "name": "Writer", "manual": true }], "rules": [{ "name": "style", "manual": true }],
            "repos": [{ "name": "app", "path": app, "created_at": at }],
            "tool_permissions": [{ "tool": "Bash", "decision": "allow" }] }],
        "response_styles": [
            { "id": id("st"), "name": "Mine", "body": "b", "created_at": at, "updated_at": at,
              "project": { "name": "app", "path": app } },
            { "id": "global", "name": "Global", "body": "b", "created_at": at, "updated_at": at }],
        "worktree_scripts": { "scripts": [{ "project": { "name": "app", "path": app }, "phase": "setup", "program": "npm" }] },
        "session_flags": {
            "flags": [
                { "id": "own", "project": { "name": "app", "path": app }, "name": "Mine", "color": "red" },
                { "id": "shared", "name": "Shared", "color": "blue" }],
            "hidden": [{ "project": { "name": "app", "path": app }, "flag_id": "shared" }],
            "runs": [{ "run_id": "r1", "flag_id": "own" }, { "run_id": "r2", "flag_id": "shared" }] },
    })
}

fn bundle(v: Value) -> Bundle {
    serde_json::from_value(v).unwrap()
}

fn edit(mut v: Value, f: impl FnOnce(&mut Value)) -> Value {
    f(&mut v);
    v
}

fn preview(incoming: Value, local: Value) -> Vec<ItemPreview> {
    build(&bundle(incoming), &bundle(local), &Unexported::default(), &[], Some(HERE), Os::Mac)
}

fn state_of(items: &[ItemPreview], key: &str) -> ItemState {
    items.iter().find(|i| i.key == key).unwrap_or_else(|| panic!("no item {key}")).state
}

fn empty() -> Value {
    json!({ "format": FORMAT, "version": VERSION, "exported_at": "now", "home_dir": HERE })
}

// ---- Pure core ---------------------------------------------------------------

#[test]
fn canonical_json_ignores_key_order() {
    let a = json!({ "b": 1, "a": { "y": [1, 2], "x": "s" } });
    let b: Value = serde_json::from_str(r#"{"a":{"x":"s","y":[1,2]},"b":1}"#).unwrap();
    assert_eq!(canonical_json(&a), r#"{"a":{"x":"s","y":[1,2]},"b":1}"#);
    assert_eq!(content_hash(&a), content_hash(&b));
}

#[test]
fn canonical_json_keeps_array_order() {
    assert_ne!(content_hash(&json!([1, 2])), content_hash(&json!([2, 1])));
}

#[test]
fn classify_covers_every_state() {
    let v = json!({ "name": "x", "n": 1 });
    assert_eq!(classify(None, &v), ItemState::New);
    assert_eq!(classify(Some(&json!({ "n": 1, "name": "x" })), &v), ItemState::Identical);
    assert_eq!(classify(Some(&json!({ "n": 2, "name": "x" })), &v), ItemState::Overwrite);
}

#[test]
fn classify_note_keeps_newer_local() {
    let mine = json!({ "content": "mine" });
    let theirs = json!({ "content": "theirs" });
    let old = "2026-01-01T00:00:00Z";
    let new = "2026-02-01T00:00:00Z";
    assert_eq!(classify_note(None, &theirs, old), ItemState::New);
    assert_eq!(classify_note(Some((&theirs, new)), &theirs, old), ItemState::Identical);
    assert_eq!(classify_note(Some((&mine, new)), &theirs, old), ItemState::KeepLocal);
    assert_eq!(classify_note(Some((&mine, new)), &theirs, new), ItemState::KeepLocal);
    assert_eq!(classify_note(Some((&mine, old)), &theirs, new), ItemState::Overwrite);
}

// ---- Preview -----------------------------------------------------------------

#[test]
fn round_trip_bundle_is_all_identical() {
    // Another machine's ids, timestamps and home: still the same items.
    let items = preview(sample("/Users/a", "X"), sample(HERE, "L"));
    assert_eq!(items.len(), 20, "one item per selectable section");
    for item in &items {
        // This machine's "app" has its own setup command: the import keeps it.
        let want = if item.section == "worktreeScripts" { ItemState::KeepLocal } else { ItemState::Identical };
        assert_eq!(item.state, want, "{}", item.key);
        assert!(!item.foreign_path);
    }
}

#[test]
fn edited_skill_is_overwrite_rest_identical() {
    let local = edit(sample(HERE, "L"), |v| v["skills"][0]["files"][1]["data"] = json!("eQ=="));
    let items = preview(sample(HERE, "X"), local);
    for item in &items {
        let want = match (item.key.as_str(), item.section) {
            ("skills:Writer", _) => ItemState::Overwrite,
            (_, "worktreeScripts") => ItemState::KeepLocal,
            _ => ItemState::Identical,
        };
        assert_eq!(item.state, want, "{}", item.key);
    }
}

#[test]
fn skill_files_in_another_order_are_identical() {
    let incoming = edit(sample(HERE, "X"), |v| {
        v["skills"][0]["files"].as_array_mut().unwrap().reverse();
    });
    assert_eq!(state_of(&preview(incoming, sample(HERE, "L")), "skills:Writer"), ItemState::Identical);
}

#[test]
fn new_mcp_is_new() {
    let local = edit(sample(HERE, "L"), |v| v["mcp_servers"] = json!([]));
    assert_eq!(state_of(&preview(sample(HERE, "X"), local), "mcpServers:fs"), ItemState::New);
}

#[test]
fn older_note_is_keep_local() {
    let local = edit(sample(HERE, "L"), |v| {
        v["notes"][0]["content"] = json!("edited here");
        v["notes"][0]["updated_at"] = json!("2026-03-01T00:00:00Z");
    });
    assert_eq!(state_of(&preview(sample(HERE, "X"), local), "notes:n1"), ItemState::KeepLocal);
}

#[test]
fn remapped_project_is_not_new() {
    let items = preview(sample("/Users/a", "X"), sample(HERE, "L"));
    assert_eq!(state_of(&items, "projects:/Users/b/app"), ItemState::Identical);

    // Found by its remapped path although the name differs here.
    let local = edit(sample(HERE, "L"), |v| v["projects"][0]["name"] = json!("renamed"));
    let items = preview(sample("/Users/a", "X"), local);
    assert_eq!(state_of(&items, "projects:/Users/b/app"), ItemState::Overwrite);
}

#[test]
fn windows_bundle_on_mac_flags_foreign_paths() {
    // Outside the Windows home: kept as written, and flagged.
    let incoming = edit(sample(r"C:\Users\a", "X"), |v| {
        v["projects"][0]["path"] = json!(r"D:\work\app");
        v["projects"][0]["repos"][0]["path"] = json!(r"D:\work\app");
    });
    let items = build(&bundle(incoming.clone()), &bundle(sample(HERE, "L")), &Unexported::default(), &[], Some(HERE), Os::Mac);
    let project = items.iter().find(|i| i.section == "projects").unwrap();
    assert!(project.foreign_path);
    assert_eq!(project.key, r"projects:D:\work\app");
    // The path finds nothing here, but `import_project` falls back to the name: this machine's
    // "app" is the one the import updates.
    assert_eq!(project.state, ItemState::Overwrite);
    assert!(items.iter().filter(|i| i.section != "projects").all(|i| !i.foreign_path));
    let local = edit(sample(HERE, "L"), |v| v["projects"] = json!([]));
    let items = build(&bundle(incoming.clone()), &bundle(local), &Unexported::default(), &[], Some(HERE), Os::Mac);
    let project = items.iter().find(|i| i.section == "projects").unwrap();
    assert_eq!((project.state, project.foreign_path), (ItemState::New, true));

    // Selecting it changes nothing for the import: with nothing unticked the bundle is as read.
    let mut b = bundle(incoming.clone());
    let skipped = skip(&mut b, &mut SecretPayload::default(), &[], Some(HERE));
    assert_eq!(skipped.count, 0);
    assert_eq!(serde_json::to_value(&b).unwrap(), serde_json::to_value(bundle(incoming)).unwrap());

    // Under the Windows home: moved to this machine's home, so found by path and not foreign.
    let incoming = edit(sample(r"C:\Users\a", "X"), |v| {
        v["projects"][0]["path"] = json!(r"C:\Users\a\app");
        v["projects"][0]["repos"][0]["path"] = json!(r"C:\Users\a\app");
    });
    let items = build(&bundle(incoming), &bundle(sample(HERE, "L")), &Unexported::default(), &[], Some(HERE), Os::Mac);
    let project = items.iter().find(|i| i.section == "projects").unwrap();
    assert_eq!(project.key, "projects:/Users/b/app");
    assert_eq!((project.state, project.foreign_path), (ItemState::Identical, false));
}

#[test]
fn crlf_only_rule_is_overwrite() {
    let incoming = edit(sample(HERE, "X"), |v| v["rules"][0]["content"] = json!("one\r\ntwo\r\n"));
    assert_eq!(state_of(&preview(incoming, sample(HERE, "L")), "rules:Style"), ItemState::Overwrite);
}

#[test]
fn skill_and_rule_match_ignore_ascii_case() {
    let local = edit(sample(HERE, "L"), |v| {
        v["skills"][0]["name"] = json!("WRITER");
        v["rules"][0]["name"] = json!("style");
        v["agents"][0]["name"] = json!("planner");
    });
    let items = preview(sample(HERE, "X"), local);
    // Found (import updates the local one), and the name differs: never `new`.
    for key in ["skills:Writer", "rules:Style", "agents:Planner"] {
        assert_eq!(state_of(&items, key), ItemState::Overwrite, "{key}");
    }
}

#[test]
fn azure_label_match_trims_and_folds_case() {
    let local = edit(sample(HERE, "L"), |v| v["azure_accounts"][0]["label"] = json!(" prod "));
    assert_eq!(state_of(&preview(sample(HERE, "X"), local), "azureAccounts:Prod"), ItemState::Overwrite);
    // Other account labels match exactly, like their import.
    let local = edit(sample(HERE, "L"), |v| v["github_accounts"][0]["label"] = json!("GH"));
    assert_eq!(state_of(&preview(sample(HERE, "X"), local), "githubAccounts:gh"), ItemState::New);
}

#[test]
fn trashed_project_counts_as_existing() {
    let local = edit(sample(HERE, "L"), |v| v["projects"] = json!([]));
    let unexported = Unexported {
        trashed: vec![ProjectRef { name: "app".into(), path: format!("{HERE}/app") }],
        ..Default::default()
    };
    let items = build(&bundle(sample(HERE, "X")), &bundle(local), &unexported, &[], Some(HERE), Os::Mac);
    assert_eq!(state_of(&items, "projects:/Users/b/app"), ItemState::Overwrite);
}

#[test]
fn pending_mcp_proposal_counts_as_existing() {
    // Export leaves an unreviewed proposal out, but the import updates (and approves) it by name.
    let local = edit(sample(HERE, "L"), |v| v["mcp_servers"] = json!([]));
    let unexported = Unexported { pending_mcp: vec!["fs".into()], ..Default::default() };
    let items = build(&bundle(sample(HERE, "X")), &bundle(local), &unexported, &[], Some(HERE), Os::Mac);
    assert_eq!(state_of(&items, "mcpServers:fs"), ItemState::Overwrite);
}

#[test]
fn group_matches_stored_name_as_is() {
    // `import_group` trims the incoming name only: a local " Docs" is another group.
    let local = edit(sample(HERE, "L"), |v| v["skill_groups"][0]["name"] = json!(" Docs"));
    assert_eq!(state_of(&preview(sample(HERE, "X"), local), "skillGroups:Docs"), ItemState::New);
    let incoming = edit(sample(HERE, "X"), |v| v["skill_groups"][0]["name"] = json!("Docs "));
    assert_eq!(state_of(&preview(incoming, sample(HERE, "L")), "skillGroups:Docs "), ItemState::Overwrite);
}

#[test]
fn claude_and_codex_sections_both_listed() {
    let local = edit(sample(HERE, "L"), |v| v["codex_accounts"] = json!([]));
    let items = preview(sample(HERE, "X"), local);
    assert_eq!(state_of(&items, "claudeAccounts:Claude Work"), ItemState::Identical);
    assert_eq!(state_of(&items, "codexAccounts:Codex Work"), ItemState::New);
}

#[test]
fn slack_thread_matches_channel_and_ts_else_id() {
    let items = preview(sample(HERE, "X"), sample(HERE, "L"));
    assert_eq!(state_of(&items, "slackThreads:C1/1.0"), ItemState::Identical);
    // No channel / ts in the file: found by id, which the local one keeps besides its pair.
    let incoming = edit(sample(HERE, "L"), |v| {
        v["slack_threads"][0]["channel_id"] = Value::Null;
        v["slack_threads"][0]["thread_ts"] = Value::Null;
    });
    assert_eq!(state_of(&preview(incoming, sample(HERE, "L")), "slackThreads:id/t-L"), ItemState::Overwrite);
}

#[test]
fn gated_and_widening_settings_are_not_items() {
    let incoming = edit(empty(), |v| {
        v["settings"] = json!({
            "default_engine": "codex",
            "extra_args": "--yolo",
            "default_permission_mode": "bypassPermissions",
            "feature.orchestration.schedules": "true",
            "not_a_portable_key": "1",
        });
    });
    let gated = vec!["feature.orchestration.schedules".to_string()];
    let items = build(&bundle(incoming), &bundle(empty()), &Unexported::default(), &gated, Some(HERE), Os::Mac);
    let got: Vec<&str> = items.iter().map(|i| i.key.as_str()).collect();
    assert_eq!(got, ["settings:default_engine"]);
}

fn sealed() -> Value {
    json!({ "kdf": "argon2id13", "opslimit": 3, "memlimit": 65536, "salt": "c2FsdA==", "nonce": "bm9uY2U=",
        "ciphertext": "SEALED-CIPHERTEXT" })
}

#[test]
fn preview_json_has_no_secret_or_content() {
    let incoming = edit(sample("/Users/a", "X"), |v| {
        v["secrets"] = sealed();
        v["settings"]["default_engine"] = json!("ghp_SETTINGVALUE");
        v["skills"][0]["files"][0]["data"] = json!("U0tJTExEQVRB");
        v["notes"][0]["content"] = json!("NOTEBODY");
        v["rules"][0]["content"] = json!("RULEBODY");
    });
    let items = preview(incoming, sample(HERE, "L"));
    let text = serde_json::to_string(&items).unwrap();
    for leak in ["SEALED-CIPHERTEXT", "ghp_SETTINGVALUE", "U0tJTExEQVRB", "NOTEBODY", "RULEBODY", "c2FsdA=="] {
        assert!(!text.contains(leak), "{leak} in {text}");
    }
    // Only the documented fields.
    let first = serde_json::to_value(&items[0]).unwrap();
    let mut fields: Vec<&str> = first.as_object().unwrap().keys().map(String::as_str).collect();
    fields.sort();
    assert_eq!(fields, ["foreignPath", "hasSecret", "key", "label", "section", "state"]);
}

#[test]
fn has_secret_only_when_sealed() {
    let items = preview(sample(HERE, "X"), sample(HERE, "L"));
    assert!(items.iter().all(|i| !i.has_secret));

    let items = preview(edit(sample(HERE, "X"), |v| v["secrets"] = sealed()), sample(HERE, "L"));
    let with: Vec<&str> = items.iter().filter(|i| i.has_secret).map(|i| i.section).collect();
    assert_eq!(with, ["mcpServers", "vpsServers", "githubAccounts", "gitlabAccounts", "googleAccounts"]);
}

#[test]
fn preview_of_5mb_bundle_is_fast() {
    let data = "A".repeat(1_200);
    let big = |tag: &str| {
        edit(sample(HERE, tag), |v| {
            v["skills"] = (0..3_000)
                .map(|i| json!({ "id": format!("s{i}-{tag}"), "name": format!("skill-{i}"), "description": "d",
                    "target": "both", "files": [{ "path": "SKILL.md", "data": data }] }))
                .collect();
            v["notes"] = (0..3_000)
                .map(|i| json!({ "id": format!("n{i}"), "title": format!("note {i}"), "content": "c".repeat(300),
                    "position": i, "created_at": "2026-01-01T00:00:00Z", "updated_at": "2026-01-02T00:00:00Z" }))
                .collect();
        })
    };
    let (incoming, local) = (big("X"), big("L"));
    assert!(serde_json::to_vec(&incoming).unwrap().len() > 4_500_000);
    let (incoming, local) = (bundle(incoming), bundle(local));
    let started = std::time::Instant::now();
    let items = build(&incoming, &local, &Unexported::default(), &[], Some(HERE), Os::Mac);
    let took = started.elapsed();
    assert!(items.len() > 6_000);
    assert!(items.iter().all(|i| i.state == ItemState::Identical || i.section == "worktreeScripts"));
    assert!(took < std::time::Duration::from_secs(2), "preview took {took:?}");
}

// ---- Skip --------------------------------------------------------------------

fn total(b: &Bundle) -> usize {
    entries(b, Some(HERE)).len()
}

#[test]
fn empty_skip_leaves_bundle_bytes_identical() {
    let incoming = edit(sample("/Users/a", "X"), |v| {
        v["skills"].as_array_mut().unwrap().push(json!({ "id": "s0", "name": "Alpha", "description": "", "target": "both",
            "files": [{ "path": "SKILL.md", "data": "eg==" }] }));
    });
    let mut b = bundle(incoming.clone());
    let before = serde_json::to_vec(&b).unwrap();
    let skipped = skip(&mut b, &mut SecretPayload::default(), &[], Some(HERE));
    assert_eq!((skipped.count, skipped.warnings.len()), (0, 0));
    assert_eq!(serde_json::to_vec(&b).unwrap(), before);
}

#[test]
fn skipped_skill_is_removed_and_counted() {
    let mut b = bundle(sample(HERE, "X"));
    let skipped = skip(&mut b, &mut SecretPayload::default(), &["skills:Writer".to_string()], Some(HERE));
    assert_eq!(skipped.count, 1);
    assert!(b.skills.is_empty());
    assert_eq!(b.rules.len(), 1);
}

#[test]
fn skipped_project_drops_its_links_styles_and_scripts() {
    // Not remapped yet at that point: the key is the remapped path, the links name the raw one.
    let mut b = bundle(sample("/Users/a", "X"));
    let skipped = skip(&mut b, &mut SecretPayload::default(), &["projects:/Users/b/app".to_string()], Some(HERE));
    assert_eq!(skipped.count, 1);
    assert!(skipped.warnings.is_empty());
    assert!(b.projects.is_empty(), "with its tool permissions and session defaults");
    let styles: Vec<&str> = b.response_styles.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(styles, ["Global"]);
    assert!(b.worktree_scripts.scripts.is_empty());
    // Its own flag, the shared flag it hides and the session mark with its flag go too.
    let flags = &b.session_flags;
    assert_eq!(flags.flags.iter().map(|f| f.id.as_str()).collect::<Vec<_>>(), ["shared"]);
    assert!(flags.hidden.is_empty());
    assert_eq!(flags.runs.iter().map(|r| r.flag_id.as_str()).collect::<Vec<_>>(), ["shared"]);
    // Notes / threads of the project are their own items.
    assert_eq!((b.notes.len(), b.slack_threads.len()), (1, 1));
}

#[test]
fn skipped_rule_in_group_warns_not_fails() {
    let mut b = bundle(sample(HERE, "X"));
    let skipped = skip(&mut b, &mut SecretPayload::default(), &["rules:Style".to_string()], Some(HERE));
    assert_eq!(skipped.count, 1);
    assert_eq!(b.rule_groups.len(), 1);
    assert_eq!(b.projects.len(), 1);
    assert_eq!(
        skipped.warnings,
        [
            "ruleGroups 'Base': rule 'Style' was unticked; linked to this computer's copy if it has one",
            "projects 'app': rule 'style' was unticked; linked to this computer's copy if it has one",
        ]
    );
}

#[test]
fn skipped_github_drops_pat_from_payload() {
    let mut b = bundle(edit(sample(HERE, "X"), |v| {
        v["github_accounts"].as_array_mut().unwrap().push(json!({ "id": "gh-keep", "label": "keep" }));
    }));
    let mut secret = SecretPayload::default();
    for id in ["gh-X", "gh-keep"] {
        secret.github.insert(id.into(), format!("pat-{id}"));
    }
    secret.gitlab.insert("gl-X".into(), "glpat".into());
    secret.google_accounts.insert("g-X".into(), "refresh".into());
    secret.mcp.insert("m-X".into(), McpSecrets::default());
    secret.servers.insert("v-X".into(), Default::default());
    let unticked: Vec<String> = ["githubAccounts:gh", "gitlabAccounts:gl", "googleAccounts:g", "mcpServers:fs", "vpsServers:box"]
        .map(String::from)
        .to_vec();
    let skipped = skip(&mut b, &mut secret, &unticked, Some(HERE));
    assert_eq!(skipped.count, 5);
    assert_eq!(secret.github.keys().collect::<Vec<_>>(), ["gh-keep"]);
    assert!(secret.gitlab.is_empty() && secret.google_accounts.is_empty());
    assert!(secret.mcp.is_empty() && secret.servers.is_empty());
}

#[test]
fn skipped_codex_account_not_in_labels() {
    let mut b = bundle(sample(HERE, "X"));
    skip(&mut b, &mut SecretPayload::default(), &["codexAccounts:Codex Work".to_string()], Some(HERE));
    let labels = format!("{:?}", Labels::of(&b));
    assert!(!labels.contains("Codex Work"), "{labels}");
    assert!(labels.contains("Claude Work"), "{labels}");

    // `gate::apply` filters before it keeps the labels and writes anything (only the
    // pre-import safety backup runs earlier).
    let src = include_str!("gate.rs").replace("\r\n", "\n");
    let body = &src[src.find("pub(super) async fn apply(").unwrap()..];
    let filtered = body.find("items::skip(").unwrap();
    assert!(filtered < body.find("hold_back(").unwrap());
    assert!(filtered < body.find("Labels::of(").unwrap());
    assert!(filtered < body.find("apply_bundle(").unwrap());
}

#[test]
fn skip_keys_equal_preview_keys() {
    let incoming = sample("/Users/a", "X");
    let items = build(&bundle(incoming.clone()), &bundle(empty()), &Unexported::default(), &[], Some(HERE), Os::Mac);
    assert_eq!(items.len(), 20);
    for item in items {
        let mut b = bundle(incoming.clone());
        let before = total(&b);
        let skipped = skip(&mut b, &mut SecretPayload::default(), std::slice::from_ref(&item.key), Some(HERE));
        assert_eq!(skipped.count, 1, "{}", item.key);
        // A project's own script entry leaves with it.
        let gone = if item.section == "projects" { 2 } else { 1 };
        assert_eq!(total(&b), before - gone, "{}", item.key);
        assert!(entries(&b, Some(HERE)).iter().all(|e| item_key(e.section, &e.id) != item.key));
    }
}

#[test]
fn skip_keys_equal_preview_keys_under_a_git_bash_home() {
    // Windows started from Git Bash: HOME `/c/Users/b`, which `local_home()` drops for both sides.
    let home = native_home(Some("/c/Users/b"), Os::Windows);
    let incoming = edit(sample(r"C:\Users\a", "X"), |v| {
        v["projects"][0]["path"] = json!(r"C:\Users\a\app");
        v["projects"][0]["repos"][0]["path"] = json!(r"C:\Users\a\app");
    });
    let items = build(&bundle(incoming.clone()), &bundle(empty()), &Unexported::default(), &[], home, Os::Windows);
    let project = items.iter().find(|i| i.section == "projects").unwrap();
    assert_eq!((project.key.as_str(), project.foreign_path), (r"projects:C:\Users\a\app", false));
    let mut b = bundle(incoming);
    let skipped = skip(&mut b, &mut SecretPayload::default(), std::slice::from_ref(&project.key), home);
    assert_eq!(skipped.count, 1);
    assert!(b.projects.is_empty());
}

#[test]
fn unknown_skip_key_is_ignored() {
    let mut b = bundle(sample(HERE, "X"));
    let before = serde_json::to_vec(&b).unwrap();
    let unknown = ["skills:Nope", "nosection:x", "Writer"].map(String::from);
    let skipped = skip(&mut b, &mut SecretPayload::default(), &unknown, Some(HERE));
    assert_eq!((skipped.count, skipped.warnings.len()), (0, 0));
    assert_eq!(serde_json::to_vec(&b).unwrap(), before);
}

#[path = "items_scripts_tests.rs"]
mod scripts;
