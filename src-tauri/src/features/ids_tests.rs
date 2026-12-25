//! Every feature id the sources name is in the registry. A prop renamed in
//! [`MODULES`] with a const left behind would otherwise turn its service off
//! without a word: [`effective`] reads an unknown id as off.

use super::*;
use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            // `/` on every OS, so the suffixes below match on Windows too.
            let name = path.display().to_string().replace('\\', "/");
            out.push((name, std::fs::read_to_string(&path).unwrap()));
        }
    }
}

/// Consts named like a feature id that are something else: (path suffix,
/// value, why).
const EXEMPT: &[(&str, &str, &str)] = &[
    ("remote/read_mark.rs", "read_mark", "a Remote host capability, not a switch"),
    ("runs/broker/proxy/tests_lfs.rs", "refs/heads/feature", "a git ref in a test fixture"),
];

/// The calls whose 2nd argument is a feature id.
const GATES: &[&str] = &["features::is_on(", "features::try_is_on(", "features::require("];

/// The feature ids `src` names, as (rule, id): `A` a `FEATURE` or
/// `<X>_FEATURE` const, `B` any other const whose value is a module id, a dot
/// and more (`CLAUDE_MIRROR`), `C` a literal passed to a gate.
fn ids_in(src: &str) -> Vec<(char, String)> {
    let mut ids = Vec::new();
    for line in src.lines() {
        let decl = line.trim_start().trim_start_matches("pub(crate) ").trim_start_matches("pub ");
        let Some((name, rest)) = decl.strip_prefix("const ").and_then(|d| d.split_once(':')) else {
            continue;
        };
        let rest = rest.trim_start();
        if !(rest.starts_with("&str") || rest.starts_with("&'static str")) {
            continue;
        }
        let Some(value) = rest.split_once("= ").and_then(|(_, v)| v.strip_prefix('"')).and_then(|v| v.split('"').next())
        else {
            continue;
        };
        let name = name.trim();
        if name == "FEATURE" || name.ends_with("_FEATURE") {
            ids.push(('A', value.to_string()));
        } else if MODULES.iter().any(|m| value.strip_prefix(m.id).is_some_and(|r| r.starts_with('.'))) {
            ids.push(('B', value.to_string()));
        }
    }
    for gate in GATES {
        for (at, _) in src.match_indices(gate) {
            // Only a literal that is the whole 2nd argument: tests that check a
            // call's text (`src.contains("features::require(db, FEATURE)")`)
            // hold the gate inside a string, followed by other quotes.
            let Some((_, arg)) = src[at + gate.len()..].split_once(',') else { continue };
            let Some((id, after)) = arg.trim_start().strip_prefix('"').and_then(|a| a.split_once('"')) else {
                continue;
            };
            if after.trim_start().starts_with(')') {
                ids.push(('C', id.to_string()));
            }
        }
    }
    ids
}

fn exempt(path: &str, id: &str) -> bool {
    EXEMPT.iter().any(|(suffix, value, _)| path.ends_with(suffix) && id == *value)
}

/// The ids of `files` (path, source) the registry does not know, as
/// `path: rule id`.
fn unknown_ids(files: &[(String, String)]) -> Vec<String> {
    files
        .iter()
        .flat_map(|(path, src)| ids_in(src).into_iter().map(move |(rule, id)| (path, rule, id)))
        .filter(|(path, _, id)| !exempt(path, id) && entry(id).is_none())
        .map(|(path, rule, id)| format!("{path}: {rule} {id}"))
        .collect()
}

#[test]
fn every_feature_id_in_the_sources_is_in_the_registry() {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    // This file's fixtures name wrong ids on purpose.
    files.retain(|(path, _)| !path.ends_with("features/ids_tests.rs"));
    let consts = files
        .iter()
        .flat_map(|(path, src)| ids_in(src).into_iter().map(move |(rule, id)| (path, rule, id)))
        .filter(|(path, rule, id)| *rule == 'A' && !exempt(path, id))
        .count();
    assert!(consts >= 32, "the scan found only {consts} FEATURE consts: did the declarations change shape?");
    assert_eq!(unknown_ids(&files), Vec::<String>::new());
}

#[test]
fn a_wrong_id_in_a_fixture_is_caught() {
    let file = |path: &str, src: &str| (path.to_string(), src.to_string());
    let files = [
        file(
            "src/a.rs",
            r#"
pub const FEATURE: &str = "sesions.board";
pub(crate) const BOARD_FEATURE: &'static str = "sessions.board";
const MIRROR: &str = "sessions.no_such";
const KEY: &str = "pr_inbox.seen";
const FEATURE_PUSH: &str = "push";
async fn f(db: &Db) {
    features::require(&db, "text_tools.nope").await.ok();
    crate::features::is_on(db, "text_tools.find_in_page").await;
    features::try_is_on(db, id).await.ok();
    assert!(src.contains("features::require(db, FEATURE)"), "{src}");
}
"#,
        ),
        file("src/remote/read_mark.rs", r#"pub const FEATURE: &str = "read_mark";"#),
        file("src/other.rs", r#"pub const FEATURE: &str = "read_mark";"#),
    ];
    assert_eq!(
        unknown_ids(&files),
        [
            "src/a.rs: A sesions.board",
            "src/a.rs: B sessions.no_such",
            "src/a.rs: C text_tools.nope",
            "src/other.rs: A read_mark",
        ]
    );
}

#[cfg(debug_assertions)]
#[tokio::test]
#[should_panic(expected = "unknown feature id: no.such")]
async fn an_unknown_id_panics_in_a_debug_build() {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    is_on(&db, "no.such").await;
}
