use std::collections::BTreeSet;
use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push((path.display().to_string(), std::fs::read_to_string(&path).unwrap()));
        }
    }
}

/// Names of every fn marked `#[tauri::command]` in the crate.
fn defined_commands() -> BTreeSet<String> {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut names = BTreeSet::new();
    for (file, src) in &files {
        let mut lines = src.lines();
        while let Some(line) = lines.next() {
            let attr = line.trim();
            if attr != "#[tauri::command]" && !(attr.starts_with("#[tauri::command(") && attr.ends_with(")]")) {
                continue;
            }
            let sig = lines.by_ref().find(|l| l.contains("fn ")).unwrap_or_else(|| panic!("{file}: no fn after {attr}"));
            let name = sig.split("fn ").nth(1).unwrap().split(|c: char| c == '(' || c == '<').next().unwrap().trim();
            assert!(names.insert(name.to_string()), "{file}: command {name} defined twice");
        }
    }
    names
}

/// Last path segment of every entry in the `generate_handler!` list.
fn registered_commands() -> Vec<String> {
    let src = include_str!("handlers.rs");
    let list = &src[src.find("generate_handler![").expect("generate_handler! in handlers.rs")..];
    let list = &list[..list.find("]))").expect("end of generate_handler!")];
    list.lines()
        .skip(1)
        .map(|l| l.trim().trim_end_matches(','))
        .filter(|l| !l.is_empty() && !l.starts_with("//"))
        .map(|l| l.rsplit("::").next().unwrap().to_string())
        .collect()
}

/// Moving the list out of lib.rs must not drop a command: the registry holds
/// each `#[tauri::command]` exactly once, and nothing else.
#[test]
fn every_command_is_registered_exactly_once() {
    let registered = registered_commands();
    let unique: BTreeSet<String> = registered.iter().cloned().collect();
    assert_eq!(unique.len(), registered.len(), "a command is registered twice");
    let defined = defined_commands();
    let missing: Vec<_> = defined.difference(&unique).collect();
    let unknown: Vec<_> = unique.difference(&defined).collect();
    assert!(missing.is_empty(), "not in generate_handler!: {missing:?}");
    assert!(unknown.is_empty(), "registered but not a #[tauri::command]: {unknown:?}");
}
