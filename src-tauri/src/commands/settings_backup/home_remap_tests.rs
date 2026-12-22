use super::*;

const WIN_A: Option<&str> = Some(r"C:\Users\a");
const MAC_A: Option<&str> = Some("/Users/a");
const MAC_B: Option<&str> = Some("/Users/b");
const LINUX_A: Option<&str> = Some("/home/a");
const LINUX_B: Option<&str> = Some("/home/b");
const WIN_B: Option<&str> = Some(r"C:\Users\b");

#[test]
fn style_of_recognises_each_shape() {
    let windows = [r"C:\x", "c:/x", "C:", r"\\srv\share\x", r"\\?\C:\x", r"\\?\UNC\srv\share", r"D:\"];
    // Volume-GUID and device paths: Windows-only even though they have no drive letter.
    let windows = [&windows[..], &[r"\\?\Volume{1}\x", r"\\?\GLOBALROOT\Device\x"]].concat();
    for p in windows {
        assert_eq!(style_of(p), PathStyle::Windows, "{p}");
    }
    for p in ["/", "/Users/a", "/home/a/x", r"/odd\name"] {
        assert_eq!(style_of(p), PathStyle::Unix, "{p}");
    }
    for p in ["", "rel/dir", r"rel\dir", "https://x/y", "file:///Users/a", "c:foo", "npx foo", "1:/x"] {
        assert_eq!(style_of(p), PathStyle::Other, "{p}");
    }
}

#[test]
fn unix_to_unix_moves_home() {
    assert_eq!(remap_home("/Users/a/w/x", MAC_A, LINUX_B), "/home/b/w/x");
    assert_eq!(remap_home("/home/a/w/x", LINUX_A, MAC_B), "/Users/b/w/x");
    assert_eq!(remap_home("/Users/a", MAC_A, LINUX_B), "/home/b");
    // A trailing separator on the path is kept, as before.
    assert_eq!(remap_home("/Users/a/w/", MAC_A, MAC_B), "/Users/b/w/");
}

#[test]
fn windows_to_unix_moves_home() {
    assert_eq!(remap_home(r"C:\Users\a\w\x", WIN_A, MAC_B), "/Users/b/w/x");
    assert_eq!(remap_home("C:/Users/a/w", WIN_A, MAC_B), "/Users/b/w");
    assert_eq!(remap_home(r"C:\Users\a/w\x", WIN_A, LINUX_B), "/home/b/w/x");
    assert_eq!(remap_home(r"C:\Users\a", WIN_A, LINUX_B), "/home/b");
}

#[test]
fn unix_to_windows_moves_home() {
    assert_eq!(remap_home("/home/a/w/x", LINUX_A, WIN_B), r"C:\Users\b\w\x");
    assert_eq!(remap_home("/Users/a/w/x", MAC_A, WIN_B), r"C:\Users\b\w\x");
    assert_eq!(remap_home("/Users/a", MAC_A, WIN_B), r"C:\Users\b");
    assert_eq!(remap_home("/Users/a/w/", MAC_A, WIN_B), r"C:\Users\b\w\");
}

#[test]
fn windows_to_windows_ignores_case_and_separator() {
    assert_eq!(remap_home(r"d:\users\A\w", Some(r"D:\Users\a\"), WIN_B), r"C:\Users\b\w");
    assert_eq!(remap_home(r"D:\Users\a\x", Some(r"D:\Users\a"), WIN_B), r"C:\Users\b\x");
    assert_eq!(remap_home("C:/Users/a/w", WIN_A, Some(r"D:\Home\b")), r"D:\Home\b\w");
    assert_eq!(remap_home(r"c:\users\ärne\x", Some(r"C:\Users\Ärne"), WIN_B), r"C:\Users\b\x");
}

#[test]
fn verbatim_and_unc_homes_match() {
    assert_eq!(remap_home(r"\\?\C:\Users\a\x", WIN_A, WIN_B), r"C:\Users\b\x");
    assert_eq!(remap_home(r"C:\Users\a\x", Some(r"\\?\C:\Users\a"), WIN_B), r"C:\Users\b\x");
    let unc = Some(r"\\SRV\share\a");
    assert_eq!(remap_home(r"\\srv\share\a\x", unc, MAC_B), "/Users/b/x");
    assert_eq!(remap_home(r"\\?\UNC\srv\share\a\x", unc, WIN_B), r"C:\Users\b\x");
    assert_eq!(remap_home("/Users/a/x", MAC_A, Some(r"\\srv\home\b")), r"\\srv\home\b\x");
}

#[test]
fn only_whole_components_match() {
    assert_eq!(remap_home("/Users/ab/x", MAC_A, MAC_B), "/Users/ab/x");
    assert_eq!(remap_home(r"C:\Users\ab\x", WIN_A, MAC_B), r"C:\Users\ab\x");
    assert_eq!(remap_home(r"C:\Users\ab\x", WIN_A, WIN_B), r"C:\Users\ab\x");
}

#[test]
fn trailing_separators_on_either_home() {
    for from in ["/Users/a/", "/Users/a//"] {
        assert_eq!(remap_home("/Users/a/x", Some(from), Some("/home/b/")), "/home/b/x", "{from}");
    }
    for from in [r"C:\Users\a\", "C:/Users/a/"] {
        assert_eq!(remap_home(r"C:\Users\a\x", Some(from), Some(r"C:\Users\b\")), r"C:\Users\b\x", "{from}");
    }
}

#[test]
fn root_or_missing_home_changes_nothing() {
    for root in ["/", r"C:\", "C:", r"\\srv\share", ""] {
        for p in ["/Users/a/x", r"C:\Users\a\x", r"\\srv\share\x"] {
            assert_eq!(remap_home(p, Some(root), MAC_B), p, "from {root:?}");
            assert_eq!(remap_home(p, MAC_A, Some(root)), p, "to {root:?}");
            assert_eq!(remap_home(p, WIN_A, Some(root)), p, "to {root:?}");
        }
    }
    assert_eq!(remap_home("/Users/a/x", None, MAC_B), "/Users/a/x");
    assert_eq!(remap_home("/Users/a/x", MAC_A, None), "/Users/a/x");
    assert_eq!(remap_home(r"C:\Users\a\x", None, None), r"C:\Users\a\x");
}

#[test]
fn paths_outside_home_are_kept() {
    // Byte-identical, never a tidied copy.
    let cases = [
        (r"D:\work\x", WIN_A, MAC_B),
        (r"D:/work\\x\", WIN_A, MAC_B),
        ("/opt/x", MAC_A, WIN_B),
        ("/opt//x/", LINUX_A, MAC_B),
        (r"C:\Users\a\x", MAC_A, MAC_B),
        ("/Users/a/x", WIN_A, WIN_B),
        (r"\\srv\share\a\x", WIN_A, MAC_B),
    ];
    for (p, from, to) in cases {
        assert_eq!(remap_home(p, from, to), p);
    }
}

#[test]
fn is_foreign_on_each_os() {
    // (path, on macOS, on Windows, on Linux)
    let cases = [
        (r"D:\work\x", true, false, true),
        ("/opt/x", false, true, false),
        (r"C:\x", true, false, true),
        (r"C:\Users\a\p", true, false, true),
        ("/Users/a/p", false, true, false),
        (r"\\server\share\p", true, false, true),
        ("/", false, true, false),
        ("c:/work", true, false, true),
        ("relative/p", false, false, false),
        (r"relative\p", false, false, false),
        (r"\\?\Volume{1}\x", true, false, true),
        (r"\\?\GLOBALROOT\Device\x", true, false, true),
    ];
    for (p, mac, windows, linux) in cases {
        assert_eq!(is_foreign(p, Os::Mac), mac, "{p} on macOS");
        assert_eq!(is_foreign(p, Os::Windows), windows, "{p} on Windows");
        assert_eq!(is_foreign(p, Os::Linux), linux, "{p} on Linux");
    }
}

#[test]
fn urls_and_relative_paths_are_untouched() {
    for p in ["https://x/y", "file:///Users/a/x", "npx foo", "rel/dir", r"rel\dir", ""] {
        assert_eq!(remap_home(p, MAC_A, MAC_B), p);
        assert_eq!(remap_home(p, WIN_A, MAC_B), p);
        assert_eq!(remap_home(p, MAC_A, WIN_B), p);
        for os in [Os::Mac, Os::Windows, Os::Linux] {
            assert!(!is_foreign(p, os), "{p} on {os:?}");
        }
    }
}

#[test]
fn same_home_returns_path_unchanged() {
    assert_eq!(remap_home(r"c:\USERS\a\x", WIN_A, WIN_A), r"c:\USERS\a\x");
    assert_eq!(remap_home(r"C:/Users/a/x/", WIN_A, Some(r"c:\users\A\")), r"C:/Users/a/x/");
    assert_eq!(remap_home("/Users/a//x/", MAC_A, Some("/Users/a/")), "/Users/a//x/");
}

#[test]
fn local_home_of_another_shape_is_ignored() {
    // Git Bash on Windows: HOME is `/c/Users/b`, which Windows reads as `\c\Users\b` on the current drive.
    assert_eq!(native_home(Some("/c/Users/b"), Os::Windows), None);
    assert_eq!(native_home(Some(r"C:\Users\b"), Os::Mac), None);
    assert_eq!(native_home(Some(r"C:\Users\b"), Os::Windows), WIN_B);
    assert_eq!(native_home(Some("/Users/b"), Os::Mac), MAC_B);
    assert_eq!(native_home(Some("/home/b"), Os::Linux), LINUX_B);
    assert_eq!(native_home(None, Os::Windows), None);

    // Windows → Windows under an MSYS HOME: the path stays importable, as before the remap.
    let to = native_home(Some("/c/Users/b"), Os::Windows);
    assert_eq!(remap_home(r"C:\Users\b\x", WIN_B, to), r"C:\Users\b\x");
    assert!(!is_foreign(&remap_home(r"C:\Users\a\x", WIN_A, to), Os::Windows));
    // Windows → macOS: a native home still remaps.
    assert_eq!(remap_home(r"C:\Users\a\x", WIN_A, native_home(MAC_B, Os::Mac)), "/Users/b/x");
}

#[test]
fn every_reader_of_the_local_home_goes_through_native_home() {
    // The preview's keys and `skip`'s keys match only when both remap onto the same home; under a
    // Git Bash HOME one raw read would key a project `/c/Users/b/x` and the other `C:\Users\a\x`.
    let unix = |s: &str| s.replace("\r\n", "\n");
    let items = unix(include_str!("items.rs"));
    for (name, src) in [("settings_backup.rs", &unix(include_str!("../settings_backup.rs"))), ("items.rs", &items), ("gate.rs", &unix(include_str!("gate.rs")))] {
        let want = usize::from(name == "items.rs");
        // Any call, also a plain `home_dir()` after a `use`.
        assert_eq!(src.matches("home_dir()").count(), want, "{name}");
        assert!(src.contains("local_home()"), "{name}");
    }
    let helper = &items[items.find("fn local_home()").expect("helper")..];
    let body = &helper[..helper.find("\n}\n").unwrap()];
    assert!(body.contains("home_dir()") && body.contains("native_home("), "{body}");
}
