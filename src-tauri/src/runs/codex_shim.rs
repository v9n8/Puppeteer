//! npm's `codex.cmd` launcher → the JS file it runs.
//!
//! `npm i -g @openai/codex` on Windows installs `codex.cmd`, a batch shim that
//! runs `node <prefix>\node_modules\@openai\codex\bin\codex.js`. Node refuses
//! to spawn a `.cmd` / `.bat` without a shell (EINVAL since the CVE-2024-27980
//! fix), so the Codex sidecar runs that JS entry with its own node instead
//! (`PUPPETEER_CODEX_ENTRY`, see `codex_bin::CodexBin::apply_env`). Pure file
//! reads, no `cfg(windows)`: the shim formats are tested on every OS.

use std::path::{Path, PathBuf};

const SHIM_HINT: &str = "install the native codex.exe or reinstall with npm (`npm i -g @openai/codex`)";
/// Yarn's global `codex.cmd` calls another (npm-style) shim; follow a few hops.
const MAX_HOPS: usize = 3;

/// A Windows batch launcher, which node cannot spawn without a shell.
pub(crate) fn is_shim(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"))
}

/// The script a shim runs, relative to the shim's folder: the first quoted
/// `%dp0%\…` / `%~dp0\…` path to a `.js` / `.cjs` / `.mjs` (or a further
/// `.cmd`). Skips `"%dp0%\node.exe"`, which only picks the node to run it with.
pub(crate) fn parse_shim_entry(text: &str) -> Option<String> {
    text.lines().flat_map(|line| line.split('"').skip(1).step_by(2)).find_map(|quoted| {
        let lower = quoted.to_ascii_lowercase();
        let prefix = ["%dp0%", "%~dp0"].iter().find(|p| lower.starts_with(*p))?;
        let rel = quoted[prefix.len()..].trim_start_matches(['\\', '/']);
        let ext = rel.rsplit_once('.')?.1.to_ascii_lowercase();
        ["js", "cjs", "mjs", "cmd", "bat"].contains(&ext.as_str()).then(|| rel.to_string())
    })
}

/// `dir` joined with a shim's `\`-separated relative path, on any OS. `None` for a
/// segment with `:` (a drive letter would replace `dir` on Windows; `x:stream` is an
/// NTFS stream): a shim's path stays under its own folder.
fn join_rel(dir: &Path, rel: &str) -> Option<PathBuf> {
    let mut parts = rel.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".");
    parts.try_fold(dir.to_path_buf(), |acc, p| (!p.contains(':')).then(|| acc.join(p)))
}

/// The `codex` script named by `package.json` `bin` (a string or `{ codex }`),
/// only when it is a file inside the package: `bin` is data, not code.
fn package_bin_entry(pkg_dir: &Path) -> Option<PathBuf> {
    let json: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(pkg_dir.join("package.json")).ok()?).ok()?;
    let bin = json.get("bin")?;
    let rel = bin.as_str().or_else(|| bin.get("codex")?.as_str())?;
    let entry = join_rel(pkg_dir, rel)?;
    let inside = entry.canonicalize().ok()?.starts_with(pkg_dir.canonicalize().ok()?);
    (inside && entry.is_file()).then_some(entry)
}

/// The script `shim` runs: `Ok(None)` for anything that is not a `.cmd` /
/// `.bat` (native `codex.exe`, macOS / Linux binaries), an error naming the fix
/// when a shim leads to no script on disk.
pub(crate) fn shim_entry(shim: &Path) -> Result<Option<PathBuf>, String> {
    if !is_shim(shim) {
        return Ok(None);
    }
    follow(shim, MAX_HOPS)
        .or_else(|| package_bin_entry(&shim.parent()?.join("node_modules").join("@openai").join("codex")))
        .map(Some)
        .ok_or_else(|| format!("Codex at {} is an npm launcher Puppeteer cannot start: {SHIM_HINT}.", shim.display()))
}

/// The script any npm / pnpm / yarn shim runs (a dev server's `pnpm.cmd`), or
/// `None`: no Codex-only fallback.
pub(crate) fn shim_script(shim: &Path) -> Option<PathBuf> {
    follow(shim, MAX_HOPS)
}

/// The script a shim's text names, through up to `hops` further shims.
fn follow(shim: &Path, hops: usize) -> Option<PathBuf> {
    let text = std::fs::read(shim).ok()?;
    let entry = join_rel(shim.parent()?, &parse_shim_entry(&String::from_utf8_lossy(&text))?)?;
    if is_shim(&entry) {
        return if hops > 1 { follow(&entry, hops - 1) } else { None };
    }
    entry.is_file().then_some(entry)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NPM10: &str = "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\r\n";
    const NPM9: &str = "@ECHO off\nSETLOCAL\nCALL :find_dp0\n\nIF EXIST \"%dp0%\\node.exe\" (\n  SET \"_prog=%dp0%\\node.exe\"\n) ELSE (\n  SET \"_prog=node\"\n  SET PATHEXT=%PATHEXT:;.JS;=;%\n)\n\n\"%_prog%\"  \"%dp0%\\node_modules\\@openai\\codex\\bin\\codex.js\" %*\nENDLOCAL\nEXIT /b %errorlevel%\n:find_dp0\nSET dp0=%~dp0\nEXIT /b\n";
    const PNPM: &str = "@SETLOCAL\r\n@IF NOT DEFINED NODE_PATH (\r\n  @SET \"NODE_PATH=C:\\Users\\me\\AppData\\Local\\pnpm\\global\\5\\node_modules\"\r\n)\r\n@IF EXIST \"%~dp0\\node.exe\" (\r\n  \"%~dp0\\node.exe\"  \"%~dp0\\..\\@openai\\codex\\bin\\codex.js\" %*\r\n) ELSE (\r\n  @SET PATHEXT=%PATHEXT:;.JS;=;%\r\n  node  \"%~dp0\\..\\@openai\\codex\\bin\\codex.js\" %*\r\n)\r\n";

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("puppeteer codex_shim {}_{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(path: &Path, text: &str) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        path.to_path_buf()
    }

    fn codex_js(prefix: &Path) -> PathBuf {
        write(&prefix.join("node_modules/@openai/codex/bin/codex.js"), "")
    }

    #[test]
    fn parses_npm_pnpm_and_yarn_shims() {
        let npm = Some("node_modules\\@openai\\codex\\bin\\codex.js".to_string());
        assert_eq!(parse_shim_entry(NPM10), npm);
        assert_eq!(parse_shim_entry(NPM9), npm);
        assert_eq!(parse_shim_entry(PNPM).as_deref(), Some("..\\@openai\\codex\\bin\\codex.js"));
        let pnpm_dp0 = "@\"%dp0%\\..\\@openai\\codex\\bin\\codex.mjs\" %*";
        assert_eq!(parse_shim_entry(pnpm_dp0).as_deref(), Some("..\\@openai\\codex\\bin\\codex.mjs"));
        let yarn = "@\"%~dp0\\..\\Data\\global\\node_modules\\.bin\\codex.cmd\"   %*\r\n";
        assert_eq!(parse_shim_entry(yarn).as_deref(), Some("..\\Data\\global\\node_modules\\.bin\\codex.cmd"));
        assert_eq!(parse_shim_entry("@ECHO off\r\n\"%dp0%\\node.exe\" %*\r\n"), None);
        assert_eq!(parse_shim_entry(""), None);
    }

    #[test]
    fn npm_shim_resolves_to_its_script_in_a_path_with_spaces() {
        let root = scratch("npm");
        let prefix = root.join("Jane Doe/AppData/Roaming/npm");
        codex_js(&prefix);
        let shim = write(&prefix.join("codex.cmd"), NPM10);
        let entry = shim_entry(&shim).unwrap().expect("an entry");
        assert!(entry.is_file() && entry.ends_with("node_modules/@openai/codex/bin/codex.js"), "{entry:?}");
        assert!(entry.starts_with(&prefix), "{entry:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn pnpm_and_yarn_shims_resolve() {
        let root = scratch("pnpm_yarn");
        let pnpm_bin = root.join("pnpm/global/5/node_modules/.bin");
        write(&root.join("pnpm/global/5/node_modules/@openai/codex/bin/codex.js"), "");
        let shim = write(&pnpm_bin.join("codex.CMD"), PNPM);
        assert!(shim_entry(&shim).unwrap().unwrap().is_file());

        // Yarn's global shim calls an npm-style one.
        let yarn_inner = root.join("Yarn/Data/global/node_modules/.bin");
        codex_js(&yarn_inner);
        write(&yarn_inner.join("codex.cmd"), NPM9);
        let outer = write(&root.join("Yarn/bin/codex.cmd"), "@\"%~dp0\\..\\Data\\global\\node_modules\\.bin\\codex.cmd\"   %*\r\n");
        let entry = shim_entry(&outer).unwrap().unwrap();
        assert!(entry.is_file() && entry.extension().unwrap() == "js", "{entry:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn unparsable_shim_falls_back_to_package_json_bin() {
        let root = scratch("pkg");
        let pkg = root.join("node_modules/@openai/codex");
        write(&pkg.join("bin/codex.js"), "");
        let shim = write(&root.join("codex.bat"), "@echo off\r\nsomething new %*\r\n");

        write(&pkg.join("package.json"), r#"{"name":"@openai/codex","bin":{"codex":"bin/codex.js"}}"#);
        assert!(shim_entry(&shim).unwrap().unwrap().ends_with("bin/codex.js"));
        write(&pkg.join("package.json"), r#"{"name":"@openai/codex","bin":"./bin/codex.js"}"#);
        assert!(shim_entry(&shim).unwrap().unwrap().ends_with("bin/codex.js"));

        // A `bin` outside the package is refused.
        write(&root.join("node_modules/evil.js"), "");
        write(&pkg.join("package.json"), r#"{"bin":{"codex":"../../evil.js"}}"#);
        assert!(shim_entry(&shim).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn shim_without_a_script_names_the_fix() {
        let root = scratch("missing");
        // Parsed entry missing on disk, no package.json either.
        let shim = write(&root.join("codex.cmd"), NPM10);
        let err = shim_entry(&shim).unwrap_err();
        assert!(err.contains("install the native codex.exe or reinstall with npm"), "{err}");
        assert!(err.contains(&shim.display().to_string()), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_shim_chain_follows_a_bat_target() {
        let root = scratch("bat");
        codex_js(&root);
        write(&root.join("inner.bat"), NPM10);
        let outer = write(&root.join("codex.cmd"), "@\"%~dp0\\inner.bat\"   %*\r\n");
        let entry = shim_entry(&outer).unwrap().expect("an entry");
        assert!(entry.is_file() && entry.ends_with("node_modules/@openai/codex/bin/codex.js"), "{entry:?}");
        assert_eq!(parse_shim_entry("\"%dp0%\\inner.bat\"").as_deref(), Some("inner.bat"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_drive_or_stream_segment_is_rejected() {
        let dir = Path::new("/base");
        assert_eq!(join_rel(dir, "C:\\evil\\x.js"), None);
        assert_eq!(join_rel(dir, "a\\x.js:stream"), None);
        assert_eq!(join_rel(dir, "..\\@openai\\codex\\bin\\codex.js"), Some(dir.join("..").join("@openai/codex/bin/codex.js")));
        let root = scratch("drive");
        let shim = write(&root.join("codex.cmd"), "@\"%dp0%\\C:\\x.js\" %*\r\n");
        let err = shim_entry(&shim).unwrap_err();
        assert!(err.contains("install the native codex.exe"), "{err}");
        assert_eq!(shim_script(&shim), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn non_shims_have_no_entry() {
        let root = scratch("native");
        for name in ["codex.exe", "codex", "codex.js"] {
            let bin = write(&root.join(name), "#!/usr/bin/env node\n");
            assert_eq!(shim_entry(&bin).unwrap(), None, "{name}");
        }
        assert!(is_shim(Path::new("C:/npm/codex.Cmd")) && is_shim(Path::new("codex.BAT")));
        assert!(!is_shim(Path::new("codex.exe")) && !is_shim(Path::new("/usr/local/bin/codex")));
        let _ = std::fs::remove_dir_all(&root);
    }
}
