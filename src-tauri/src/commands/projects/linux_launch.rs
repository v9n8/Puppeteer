//! Which editor / browser "Open in VS Code" / "Open in Chrome" start on Linux: the first one
//! installed, in a fixed order. Distributions ship VS Code as `code`, `code-insiders`, VSCodium
//! or a Flatpak, and Chrome under several names (or only Chromium), so one hardcoded name
//! failed on many machines.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

/// Tried in this order on PATH; the Flatpak VS Code comes after all of them.
const EDITORS: &[&str] = &["code", "code-insiders", "codium"];
const VSCODE_FLATPAK: &str = "com.visualstudio.code";
/// `xdg-open` last: the desktop's default handler, which for a folder is the file manager.
const BROWSERS: &[&str] = &[
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "xdg-open",
];

/// What to run: an argv, never a shell command line, so no character of a path is interpreted.
#[derive(Debug, PartialEq)]
struct Launch {
    program: PathBuf,
    args: Vec<String>,
}

/// The first of `candidates` that `which` finds, as the absolute path it found.
fn first_found(candidates: &[&str], which: &dyn Fn(&str) -> Option<PathBuf>) -> Option<PathBuf> {
    candidates.iter().find_map(|name| which(name))
}

/// `code` → `code-insiders` → `codium` → `flatpak run com.visualstudio.code`, then `<path> [file]`.
/// The Flatpak only when `flatpak` is on PATH and the app is installed: `flatpak run` of a missing
/// app starts fine and fails afterwards, so trying it would not tell.
fn editor_launch(
    which: &dyn Fn(&str) -> Option<PathBuf>,
    flatpak_has: &dyn Fn(&str) -> bool,
    path: &str,
    file: Option<&str>,
) -> Option<Launch> {
    let mut args = Vec::new();
    let program = match first_found(EDITORS, which) {
        Some(editor) => editor,
        None => {
            let flatpak = which("flatpak").filter(|_| flatpak_has(VSCODE_FLATPAK))?;
            args.extend(["run".to_string(), VSCODE_FLATPAK.to_string()]);
            flatpak
        }
    };
    args.push(path.to_string());
    args.extend(file.map(str::to_string));
    Some(Launch { program, args })
}

/// `google-chrome` → `google-chrome-stable` → `chromium` → `chromium-browser` → `xdg-open`, then `<path>`.
fn browser_launch(which: &dyn Fn(&str) -> Option<PathBuf>, path: &str) -> Option<Launch> {
    let program = first_found(BROWSERS, which)?;
    Some(Launch {
        program,
        args: vec![path.to_string()],
    })
}

/// Where Flatpak keeps an installed app by default: per user first, then system-wide.
/// No (or an empty) HOME → system-wide only, never a folder relative to the working directory.
fn flatpak_app_dirs(home: Option<&Path>, app_id: &str) -> Vec<PathBuf> {
    let user = home
        .filter(|h| !h.as_os_str().is_empty())
        .map(|h| h.join(".local/share/flatpak/app").join(app_id));
    user.into_iter()
        .chain([Path::new("/var/lib/flatpak/app").join(app_id)])
        .collect()
}

/// The folders of `path` to look in: only absolute ones. An empty entry means the working
/// folder and a relative one is read from it, so a cloned repo's `bin/code` could run instead.
fn absolute_path_dirs(path: &OsStr) -> Vec<PathBuf> {
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .collect()
}

/// The process PATH, as `Command::new("code")` used it, absolute folders only, in order.
#[cfg(target_os = "linux")]
fn which_on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    absolute_path_dirs(&path)
        .iter()
        .find_map(|dir| crate::runs::codex_bin::find_on_path(name, dir.as_os_str()))
}

#[cfg(target_os = "linux")]
fn spawn(launch: Launch, what: &str) -> Result<(), String> {
    use crate::procs::HideConsole;
    std::process::Command::new(&launch.program).hide_console()
        .args(&launch.args)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Failed to open {what}: {e}"))
}

#[cfg(target_os = "linux")]
pub(super) fn open_editor(path: &str, file: Option<&str>) -> Result<(), String> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let flatpak_has = |id: &str| {
        flatpak_app_dirs(home.as_deref(), id)
            .iter()
            .any(|d| d.is_dir())
    };
    let launch = editor_launch(&which_on_path, &flatpak_has, path, file).ok_or_else(|| {
        format!(
            "VS Code not found: tried {} and the Flatpak {VSCODE_FLATPAK}",
            EDITORS.join(", ")
        )
    })?;
    spawn(launch, "VS Code")
}

#[cfg(target_os = "linux")]
pub(super) fn open_browser(path: &str) -> Result<(), String> {
    let launch = browser_launch(&which_on_path, path)
        .ok_or_else(|| format!("No browser found: tried {}", BROWSERS.join(", ")))?;
    // Name the program found: it may be Chromium or `xdg-open`, not Chrome.
    let name = launch
        .program
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    spawn(launch, &name)
}

#[cfg(test)]
mod tests {
    use super::{
        absolute_path_dirs, browser_launch, editor_launch, flatpak_app_dirs, Launch, BROWSERS,
        EDITORS, VSCODE_FLATPAK,
    };
    use std::ffi::OsStr;
    use std::path::{Path, PathBuf};

    /// A PATH holding exactly `installed`, each in /usr/bin.
    fn which_of<'a>(installed: &'a [&'a str]) -> impl Fn(&str) -> Option<PathBuf> + 'a {
        move |name| {
            installed
                .contains(&name)
                .then(|| PathBuf::from(format!("/usr/bin/{name}")))
        }
    }

    fn launch(program: &str, args: &[&str]) -> Option<Launch> {
        Some(Launch {
            program: PathBuf::from(program),
            args: args.iter().map(|a| a.to_string()).collect(),
        })
    }

    #[test]
    fn editor_tries_code_then_insiders_then_codium_then_flatpak() {
        let no_app = |_: &str| false;
        let has_vscode = |id: &str| id == VSCODE_FLATPAK;
        let editor =
            |installed: &[&str], flatpak_has: &dyn Fn(&str) -> bool, file: Option<&str>| {
                editor_launch(&which_of(installed), flatpak_has, "/p", file)
            };

        assert_eq!(
            editor(
                &["code", "code-insiders", "codium"],
                &no_app,
                Some("/p/a.md")
            ),
            launch("/usr/bin/code", &["/p", "/p/a.md"])
        );
        assert_eq!(
            editor(&["code-insiders", "codium"], &no_app, None),
            launch("/usr/bin/code-insiders", &["/p"])
        );
        assert_eq!(
            editor(&["codium"], &no_app, Some("/p/a.md")),
            launch("/usr/bin/codium", &["/p", "/p/a.md"])
        );
        // A real editor on PATH wins over an installed Flatpak.
        assert_eq!(
            editor(&["codium", "flatpak"], &has_vscode, None),
            launch("/usr/bin/codium", &["/p"])
        );
        assert_eq!(
            editor(&["flatpak"], &has_vscode, Some("/p/a.md")),
            launch(
                "/usr/bin/flatpak",
                &["run", VSCODE_FLATPAK, "/p", "/p/a.md"]
            )
        );
        assert_eq!(
            editor(&["flatpak"], &has_vscode, None),
            launch("/usr/bin/flatpak", &["run", VSCODE_FLATPAK, "/p"])
        );
        // `flatpak` without the app, or the app without `flatpak`: nothing to start.
        assert_eq!(editor(&["flatpak"], &no_app, None), None);
        assert_eq!(editor(&[], &has_vscode, None), None);
    }

    #[test]
    fn browser_tries_chrome_then_chromium_then_xdg_open() {
        for name in BROWSERS {
            assert_eq!(
                browser_launch(&which_of(&[name]), "/p"),
                launch(&format!("/usr/bin/{name}"), &["/p"])
            );
        }
        let browser = |installed: &[&str]| browser_launch(&which_of(installed), "/p");
        assert_eq!(
            browser(&["google-chrome-stable", "xdg-open"]),
            launch("/usr/bin/google-chrome-stable", &["/p"])
        );
        assert_eq!(
            browser(&["xdg-open", "chromium-browser", "chromium"]),
            launch("/usr/bin/chromium", &["/p"])
        );
        assert_eq!(
            browser(&["xdg-open", "google-chrome"]),
            launch("/usr/bin/google-chrome", &["/p"])
        );
        assert_eq!(browser(&[]), None);
    }

    #[test]
    fn flatpak_app_dirs_are_user_then_system() {
        assert_eq!(
            flatpak_app_dirs(Some(Path::new("/home/u")), VSCODE_FLATPAK),
            vec![
                PathBuf::from("/home/u/.local/share/flatpak/app/com.visualstudio.code"),
                PathBuf::from("/var/lib/flatpak/app/com.visualstudio.code"),
            ]
        );
        let system_only = vec![PathBuf::from("/var/lib/flatpak/app/com.visualstudio.code")];
        assert_eq!(flatpak_app_dirs(None, VSCODE_FLATPAK), system_only);
        assert_eq!(
            flatpak_app_dirs(Some(Path::new("")), VSCODE_FLATPAK),
            system_only
        );
    }

    #[test]
    fn only_absolute_path_entries_are_searched() {
        // Absolute and PATH-joined the host's way (`/usr/bin` is not absolute on Windows).
        let (a, b) = (std::env::temp_dir().join("a"), std::env::temp_dir().join("b"));
        let dirs = |list: &[&Path]| absolute_path_dirs(&std::env::join_paths(list).unwrap());
        assert_eq!(dirs(&[&a, Path::new(""), &b]), [a.clone(), b]);
        assert_eq!(dirs(&[Path::new(""), Path::new("bin"), &a]), [a]);
        assert_eq!(absolute_path_dirs(OsStr::new("")), Vec::<PathBuf>::new());
    }

    #[test]
    fn candidate_lists_keep_the_required_order() {
        assert_eq!(EDITORS, ["code", "code-insiders", "codium"]);
        assert_eq!(VSCODE_FLATPAK, "com.visualstudio.code");
        assert_eq!(
            BROWSERS,
            [
                "google-chrome",
                "google-chrome-stable",
                "chromium",
                "chromium-browser",
                "xdg-open"
            ]
        );
    }
}
