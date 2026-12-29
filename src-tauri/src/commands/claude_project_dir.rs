//! The folder the Claude CLI files a project's transcripts under in a `projects/` store.
//!
//! Mirrors the SDK (`al()` in claude-agent-sdk's `sdk.mjs`): every UTF-16 unit that is not an
//! ASCII letter or digit becomes `-` (its regex has no `u` flag, so an emoji gives `--`), and a
//! name longer than 200 is cut to `<first 200>-<hash of the path>`. The hash is not recomputed,
//! as a CLI build may hash differently: a cut folder is found by its prefix. Readers check the
//! session id / cwd themselves; a copy goes only to a cut folder holding a transcript of its cwd.

use std::path::{Path, PathBuf};

/// The CLI cuts a longer folder name and appends `-<hash>`.
const CLI_NAME_MAX: usize = 200;

/// `/Users/x/Tools/puppeteer` → `-Users-x-Tools-puppeteer`. The result is ASCII, so slicing it
/// by byte is safe.
pub(crate) fn encode_project_dir(path: &str) -> String {
    path.encode_utf16()
        .map(|u| char::from_u32(u32::from(u)).filter(char::is_ascii_alphanumeric).unwrap_or('-'))
        .collect()
}

/// The existing folders of a session started in `cwd` in `store`: the folder itself, or for a
/// cut name every folder named `<first 200>-…`, sorted so the first is stable across OSes.
pub(crate) fn store_dirs(store: &Path, cwd: &str) -> Vec<PathBuf> {
    store_dirs_with(store, cwd, cfg!(windows))
}

fn store_dirs_with(store: &Path, cwd: &str, fold: bool) -> Vec<PathBuf> {
    let name = encode_project_dir(cwd);
    if name.len() <= CLI_NAME_MAX {
        let dir = store.join(name);
        return if dir.is_dir() { vec![dir] } else { Vec::new() };
    }
    let prefix = format!("{}-", &name[..CLI_NAME_MAX]);
    // A store that does not exist (an account that never ran Claude) holds nothing, as before.
    let Ok(entries) = std::fs::read_dir(store) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| has_cut_prefix(n, &prefix, fold)))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    dirs.sort();
    dirs
}

/// The folder a copy of a session started in `cwd` goes to in `store`: the name itself (the
/// caller makes it), or for a cut name the first folder [`store_dirs`] finds that holds a
/// transcript started in `cwd`, as the CLI picks among folders sharing the prefix. `None` when
/// none does: a cut folder without one may be another project's, and the CLI's hash is not
/// recomputed (see the module doc). So a project's own cut folder with no transcript left is
/// no target either.
pub(crate) fn account_project_dir(store: &Path, cwd: &str) -> Option<PathBuf> {
    account_project_dir_with(store, cwd, cfg!(windows))
}

fn account_project_dir_with(store: &Path, cwd: &str, fold: bool) -> Option<PathBuf> {
    let name = encode_project_dir(cwd);
    if name.len() <= CLI_NAME_MAX {
        return Some(store.join(name));
    }
    store_dirs_with(store, cwd, fold).into_iter().find(|dir| holds_cwd(dir, cwd, fold))
}

/// `dir` holds a `*.jsonl` whose first `cwd` is `cwd`, ignoring ASCII case when `fold` (as
/// [`has_cut_prefix`]). Stops at the first match.
fn holds_cwd(dir: &Path, cwd: &str, fold: bool) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else { return false };
    entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "jsonl") && p.is_file())
        .filter_map(|p| super::session_scope::transcript_cwd(&p))
        .any(|c| if fold { c.eq_ignore_ascii_case(cwd) } else { c == cwd })
}

/// `name` starts with the cut-name `prefix`, ignoring ASCII case when `fold`: on Windows the SDK
/// lowercases both sides of this scan, as NTFS ignores case (`C:\` vs `c:\` in a stored cwd).
fn has_cut_prefix(name: &str, prefix: &str, fold: bool) -> bool {
    if !fold {
        return name.starts_with(prefix);
    }
    // `get` is `None` mid-character, and an ASCII prefix cannot match there anyway.
    name.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

/// A folder can only hold sessions started in `path` or below it when its name starts with the
/// first `min(200, len)` characters of `path`'s name; ASCII case is ignored on Windows, as in
/// `store_dirs`.
pub(crate) fn name_may_match(dir_name: &str, path: &str) -> bool {
    name_may_match_with(dir_name, path, cfg!(windows))
}

fn name_may_match_with(dir_name: &str, path: &str, fold: bool) -> bool {
    let name = encode_project_dir(path);
    has_cut_prefix(dir_name, &name[..name.len().min(CLI_NAME_MAX)], fold)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn temp_store(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer-cpd-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A transcript in `dir` whose first line records `cwd`, as the CLI writes it.
    fn write_transcript(dir: &Path, file: &str, cwd: &str) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(file), format!("{}\n", serde_json::json!({ "type": "user", "cwd": cwd }))).unwrap();
    }

    #[test]
    fn a_character_outside_the_bmp_takes_two_dashes_as_in_the_cli() {
        assert_eq!(encode_project_dir("/a/\u{1f680}b"), "-a---b");
        // NFC and NFD forms of `/Dự án`, as the SDK's regex encodes them.
        assert_eq!(encode_project_dir("/D\u{1ef1} \u{e1}n"), "-D---n");
        assert_eq!(encode_project_dir("/Du\u{31b}\u{323} a\u{301}n"), "-Du---a-n");
        assert_eq!(encode_project_dir("/Users/x/Tools/puppeteer"), "-Users-x-Tools-puppeteer");
    }

    #[test]
    fn a_name_up_to_200_is_the_folder_itself() {
        let store = temp_store("exact");
        let cwd = format!("/{}", "a".repeat(199));
        assert_eq!(store_dirs(&store, &cwd), Vec::<PathBuf>::new());
        let dir = store.join(encode_project_dir(&cwd));
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(store_dirs(&store, &cwd), [dir]);
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn a_longer_name_finds_every_folder_cut_to_its_first_200() {
        let store = temp_store("cut");
        let cwd = format!("/{}", "b".repeat(249));
        let head = &encode_project_dir(&cwd)[..CLI_NAME_MAX];
        for dir in [format!("{head}-zz9"), format!("{head}-abc123"), format!("{head}x")] {
            fs::create_dir_all(store.join(dir)).unwrap();
        }
        // A file is no transcript folder.
        fs::write(store.join(format!("{head}-f")), "").unwrap();
        assert_eq!(store_dirs(&store, &cwd), [store.join(format!("{head}-abc123")), store.join(format!("{head}-zz9"))]);
        // A store that does not exist holds nothing.
        assert_eq!(store_dirs(&store.join("missing"), &cwd), Vec::<PathBuf>::new());
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn a_cut_name_ignores_ascii_case_only_where_the_cli_does() {
        assert!(has_cut_prefix("C--Users-X-abc-1x", "c--users-x-abc-", true));
        assert!(!has_cut_prefix("C--Users-X-abc-1x", "c--users-x-abc-", false));
        assert!(has_cut_prefix("c--users-x-abc-1x", "c--users-x-abc-", false));
        assert!(!has_cut_prefix("c--users", "c--users-x-abc-", true));
        assert!(!has_cut_prefix("\u{e9}-x", "e-", true));
    }

    #[test]
    fn a_folder_name_ignores_ascii_case_only_with_windows_fold() {
        assert!(name_may_match_with("c--Users-An-Repo", r"C:\Users\An\Repo", true));
        assert!(!name_may_match_with("c--Users-An-Repo", r"C:\Users\An\Repo", false));
        assert!(name_may_match_with("c--users-an-repo-sub", r"C:\Users\An\Repo", true));
        assert!(!name_may_match_with("c--Users-Other", r"C:\Users\An\Repo", true));
    }

    #[test]
    fn a_folder_name_may_match_its_first_200_characters() {
        let long = format!("/{}", "c".repeat(249));
        let head = encode_project_dir(&long)[..CLI_NAME_MAX].to_string();
        assert!(name_may_match(&format!("{head}-abc123"), &long));
        assert!(name_may_match("-x-app-tasks", "/x/app"));
        assert!(!name_may_match("-x-other", "/x/app"));
        let other = format!("{}d{}-abc123", &head[..150], &head[151..]);
        assert!(!name_may_match(&other, &long));
    }

    #[test]
    fn an_account_folder_is_the_name_itself_or_the_cut_one_already_there() {
        let store = temp_store("account");
        // A name up to 200 is the folder itself, made or not.
        let short = "/x/app";
        assert_eq!(account_project_dir(&store, short), Some(store.join("-x-app")));
        // A cut name has no folder until the CLI made one: its hash is not guessed.
        let cwd = format!("/{}", "d".repeat(249));
        assert_eq!(account_project_dir(&store, &cwd), None);
        let head = &encode_project_dir(&cwd)[..CLI_NAME_MAX];
        for dir in [format!("{head}-zz9"), format!("{head}-abc")] {
            fs::create_dir_all(store.join(dir)).unwrap();
        }
        // Cut folders without a transcript of `cwd` may be another project's.
        assert_eq!(account_project_dir(&store, &cwd), None);
        // The one holding it wins, not the first by name.
        write_transcript(&store.join(format!("{head}-zz9")), "s.jsonl", &cwd);
        assert_eq!(account_project_dir(&store, &cwd), Some(store.join(format!("{head}-zz9"))));
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn a_cut_name_goes_to_the_folder_holding_its_cwd() {
        let store = temp_store("holds");
        // Two paths over 200 that share their first 200 encoded characters.
        let (p1, p2) = (format!("/{}1", "d".repeat(249)), format!("/{}2", "d".repeat(249)));
        let head = &encode_project_dir(&p1)[..CLI_NAME_MAX];
        assert_eq!(head, &encode_project_dir(&p2)[..CLI_NAME_MAX]);
        let (a, b) = (store.join(format!("{head}-a")), store.join(format!("{head}-b")));
        write_transcript(&a, "s.jsonl", &p1);
        // Only P1's folder: P2 has none, so nothing is copied.
        assert_eq!(account_project_dir(&store, &p2), None);
        // A file that is no transcript does not count.
        fs::write(a.join("t.txt"), format!("{}\n", serde_json::json!({ "cwd": p2 }))).unwrap();
        assert_eq!(account_project_dir(&store, &p2), None);
        write_transcript(&b, "t.jsonl", &p2);
        assert_eq!(account_project_dir(&store, &p2), Some(b));
        assert_eq!(account_project_dir(&store, &p1), Some(a));
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn a_cut_folder_matches_a_cwd_of_other_case_only_with_fold() {
        let store = temp_store("fold");
        let cwd = format!(r"C:\{}", "e".repeat(249));
        let head = &encode_project_dir(&cwd)[..CLI_NAME_MAX];
        // The CLI recorded `c:\` where we ask for `C:\` (NTFS ignores case).
        write_transcript(&store.join(format!("{head}-a")), "s.jsonl", &cwd.to_lowercase());
        assert_eq!(account_project_dir_with(&store, &cwd, true), Some(store.join(format!("{head}-a"))));
        assert_eq!(account_project_dir_with(&store, &cwd, false), None);
        let _ = fs::remove_dir_all(&store);
    }
}
