//! A dev server's `command` → the program to spawn, without a shell.
//!
//! A bare name is looked up on the server's own PATH with PATHEXT, so `pnpm`
//! finds `pnpm.cmd` on Windows. A batch shim (`.cmd` / `.bat`) is run as the
//! node script it wraps (the RV-03 shim parser, `codex_shim::shim_script`);
//! one that names no script runs as the `.cmd` through std `Command`, which
//! escapes its arguments and refuses unsafe ones. Never `cmd` with a joined
//! command line. Elsewhere the PATH hit is the program, as before.

use crate::runs::codex_bin::find_on_path_with;
use crate::runs::codex_shim;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub program: PathBuf,
    /// Arguments before the entry's own `args` (the shim's script).
    pub pre_args: Vec<PathBuf>,
}

/// `command` resolved on `path_var` (the child's PATH) with `exts` (PATHEXT;
/// `[""]` off Windows). A command with a separator is used as given.
pub(crate) fn resolve_launch(command: &str, path_var: Option<&OsStr>, exts: &[String]) -> Result<Launch, String> {
    let given = Path::new(command);
    let program = if given.components().count() > 1 || given.is_absolute() {
        given.to_path_buf()
    } else {
        path_var
            .and_then(|p| find_on_path_with(command, p, exts))
            .ok_or_else(|| format!("`{command}` was not found on the dev server's PATH."))?
    };
    if !codex_shim::is_shim(&program) {
        return Ok(Launch { program, pre_args: Vec::new() });
    }
    let node = || {
        // The same choice the shim makes: its own node.exe first, then PATH.
        let local = program.parent()?.join("node.exe");
        if local.is_file() {
            return Some(local);
        }
        path_var.and_then(|p| find_on_path_with("node", p, exts))
    };
    Ok(match codex_shim::shim_script(&program).and_then(|script| Some((node()?, script))) {
        Some((node, script)) => Launch { program: node, pre_args: vec![script] },
        None => Launch { program, pre_args: Vec::new() },
    })
}

/// The child's PATH from the env it is given; Windows names are case-insensitive.
pub(crate) fn child_path(env: &[(OsString, OsString)]) -> Option<OsString> {
    env.iter()
        .find(|(k, _)| if cfg!(windows) { k.eq_ignore_ascii_case("PATH") } else { k == "PATH" })
        .map(|(_, v)| v.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXTS: [&str; 3] = [".EXE", ".CMD", ""];
    const PNPM_SHIM: &str = "@ECHO off\r\nSETLOCAL\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n)\r\n\"%_prog%\"  \"%dp0%\\node_modules\\pnpm\\bin\\pnpm.cjs\" %*\r\n";

    fn exts() -> Vec<String> {
        EXTS.iter().map(|e| e.to_string()).collect()
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer dev_server_launch {}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// An executable file (the mode bit matters off Windows).
    fn exe(path: &Path, text: &str) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        path.to_path_buf()
    }

    fn path_of(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn picks_pnpm_cmd_from_path_and_runs_its_script_with_node() {
        let root = scratch("shim");
        let empty = root.join("empty");
        std::fs::create_dir_all(&empty).unwrap();
        let npm = root.join("Jane Doe/npm");
        let shim = exe(&npm.join("pnpm.CMD"), PNPM_SHIM);
        let script = exe(&npm.join("node_modules/pnpm/bin/pnpm.cjs"), "");
        let nodejs = exe(&root.join("nodejs/node.EXE"), "");
        let path = path_of(&[&empty, &npm, &root.join("nodejs")]);

        let l = resolve_launch("pnpm", Some(&path), &exts()).unwrap();
        assert_eq!(l, Launch { program: nodejs, pre_args: vec![script.clone()] }, "node from PATH");

        // The shim's own node.exe wins, as in the shim.
        let local = exe(&npm.join("node.exe"), "");
        let l = resolve_launch("pnpm", Some(&path), &exts()).unwrap();
        assert_eq!(l, Launch { program: local, pre_args: vec![script] });
        assert!(shim.is_file());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shim_without_a_script_or_node_runs_as_the_cmd() {
        let root = scratch("plain");
        let bin = root.join("bin");
        let shim = exe(&bin.join("yarn.CMD"), "@echo off\r\nsomething new %*\r\n");
        let l = resolve_launch("yarn", Some(&path_of(&[&bin])), &exts()).unwrap();
        assert_eq!(l, Launch { program: shim, pre_args: vec![] });

        // A script but no node anywhere: the .cmd itself.
        let shim = exe(&bin.join("pnpm.CMD"), PNPM_SHIM);
        exe(&bin.join("node_modules/pnpm/bin/pnpm.cjs"), "");
        let l = resolve_launch("pnpm", Some(&path_of(&[&bin])), &exts()).unwrap();
        assert_eq!(l, Launch { program: shim, pre_args: vec![] });
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_native_exe_and_a_path_are_used_as_they_are() {
        let root = scratch("native");
        let bin = root.join("bin");
        let native = exe(&bin.join("pnpm.EXE"), "");
        exe(&bin.join("pnpm.CMD"), PNPM_SHIM);
        let l = resolve_launch("pnpm", Some(&path_of(&[&bin])), &exts()).unwrap();
        assert_eq!(l, Launch { program: native, pre_args: vec![] });
        let l = resolve_launch("./node_modules/.bin/vite", None, &exts()).unwrap();
        assert_eq!(l.program, PathBuf::from("./node_modules/.bin/vite"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_command_names_itself() {
        let root = scratch("missing");
        let err = resolve_launch("pnpm", Some(&path_of(&[&root])), &exts()).unwrap_err();
        assert!(err.contains("`pnpm`"), "{err}");
        let err = resolve_launch("pnpm", None, &exts()).unwrap_err();
        assert!(err.contains("`pnpm`"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn child_path_reads_the_given_env() {
        let env: Vec<(OsString, OsString)> = vec![("HOME".into(), "/h".into()), ("PATH".into(), "/bin".into())];
        assert_eq!(child_path(&env), Some("/bin".into()));
        let env: Vec<(OsString, OsString)> = vec![("Path".into(), "C:\\bin".into())];
        assert_eq!(child_path(&env).is_some(), cfg!(windows));
        assert_eq!(child_path(&[]), None);
    }

    // No shell in the dev-server or MCP-install launch path: no `cmd /c` with a joined string.
    #[test]
    fn launch_sources_never_go_through_cmd() {
        let slash_c = ['"', '/'].iter().collect::<String>();
        for src in [
            include_str!("dev_server_launch.rs"),
            include_str!("dev_servers.rs"),
            include_str!("../commands/mcp_packages.rs"),
        ] {
            for flag in ["C\"", "c\"", "S\""] {
                assert!(!src.contains(&format!("{slash_c}{flag}")), "a cmd switch in the launch path");
            }
            assert!(!src.contains(&["cmd", ".exe"].concat()), "the cmd shell in the launch path");
        }
    }
}
