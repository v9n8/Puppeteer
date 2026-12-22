use super::*;
use std::fs;

/// A fake HOME + app data dir under a temp dir.
struct Fixture {
    root: PathBuf,
    home: PathBuf,
    policy: SecretPaths,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("puppeteer-guard-{}", uuid::Uuid::new_v4())).canonicalize_parent();
        let home = root.join("home");
        let support = home.join("Library/Application Support");
        let app_data = support.join("io.github.v9n8.puppeteer");
        for d in [
            home.join(".ssh"),
            home.join(".aws"),
            home.join(".claude/projects/p"),
            home.join(".codex/sessions/2026"),
            home.join("proj/src"),
            app_data.join("server-keys"),
            app_data.join("claude-accounts/a1"),
            support.join("io.github.v9n8.puppeteer.dev/azure-accounts"),
            support.join("Other App"),
            home.join("Library/Keychains"),
            home.join(".terraform.d"),
        ] {
            fs::create_dir_all(&d).unwrap();
        }
        for f in [
            ".ssh/id_ed25519",
            ".aws/credentials",
            ".claude/.credentials.json",
            ".claude.json",
            ".claude.json.backup",
            ".claude/projects/p/s.jsonl",
            ".codex/auth.json",
            ".codex/sessions/2026/r.jsonl",
            ".netrc",
            "proj/src/main.rs",
            "Library/Application Support/io.github.v9n8.puppeteer/server-keys/k",
            "Library/Application Support/io.github.v9n8.puppeteer/claude-accounts/a1/.credentials.json",
            "Library/Application Support/io.github.v9n8.puppeteer.dev/azure-accounts/t",
            "Library/Application Support/Other App/x",
            "Library/Keychains/login.keychain-db",
            ".zsh_history",
            ".bash_history",
            ".vault-token",
            ".pgpass",
            ".terraform.d/credentials.tfrc.json",
            "proj/.env",
            "proj/.env.local",
            "proj/.env.example",
            "proj/.env.sample",
            "proj/.env.template",
        ] {
            fs::write(home.join(f), b"x").unwrap();
        }
        let policy = SecretPaths::new(Some(&home), Some(&app_data));
        Fixture { root, home, policy }
    }

    fn p(&self, rel: &str) -> String {
        self.home.join(rel).to_string_lossy().into_owned()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

trait CanonParent {
    fn canonicalize_parent(self) -> PathBuf;
}
impl CanonParent for PathBuf {
    /// The temp dir itself may sit behind a symlink (`/var` → `/private/var`).
    fn canonicalize_parent(self) -> PathBuf {
        // Windows: `canonicalize` gives a `\\?\` path, where the tests' `a/b` joins break.
        if cfg!(windows) {
            return self;
        }
        let parent = self.parent().unwrap().canonicalize().unwrap();
        parent.join(self.file_name().unwrap())
    }
}

#[test]
fn credential_stores_are_not_readable() {
    let fx = Fixture::new();
    for rel in [
        ".ssh/id_ed25519",
        ".ssh",
        ".aws/credentials",
        ".claude/.credentials.json",
        ".claude.json",
        ".claude.json.backup",
        ".codex/auth.json",
        ".netrc",
        "Library/Application Support/io.github.v9n8.puppeteer/server-keys/k",
        "Library/Application Support/io.github.v9n8.puppeteer/claude-accounts/a1/.credentials.json",
        // The other build's data dir too.
        "Library/Application Support/io.github.v9n8.puppeteer.dev/azure-accounts/t",
        "Library/Keychains/login.keychain-db",
        // Shell history, Vault / PostgreSQL / Terraform tokens, a project's dotenv files.
        ".zsh_history",
        ".bash_history",
        ".vault-token",
        ".pgpass",
        ".terraform.d/credentials.tfrc.json",
        "proj/.env",
        "proj/.env.local",
    ] {
        let err = fx.policy.check(&fx.p(rel)).unwrap_err();
        assert!(err.starts_with("permission denied"), "{rel}: {err}");
    }
}

#[test]
fn ordinary_files_and_transcripts_stay_readable() {
    let fx = Fixture::new();
    for rel in [
        "proj/src/main.rs",
        ".claude/projects/p/s.jsonl",
        ".codex/sessions/2026/r.jsonl",
        "Library/Application Support/Other App/x",
        // Dotenv templates hold no secrets.
        "proj/.env.example",
        "proj/.env.sample",
        "proj/.env.template",
    ] {
        let got = fx.policy.check(&fx.p(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        assert_eq!(got, fx.home.join(rel).canonicalize().unwrap());
    }
    assert!(fx.policy.check(&fx.p("proj/nope.txt")).unwrap_err().starts_with("not found"));
}

#[test]
fn dot_dot_and_case_tricks_resolve_first() {
    let fx = Fixture::new();
    for rel in ["proj/src/../../.ssh/id_ed25519", "proj/../.aws/./credentials", ".codex/sessions/../auth.json"] {
        assert!(fx.policy.check(&fx.p(rel)).is_err(), "{rel}");
    }
    // Case-insensitive volumes (macOS) open `.SSH` as `.ssh`.
    assert!(fx.policy.denies(&fx.home.join(".SSH/id_ed25519")));
    assert!(fx.policy.denies(&fx.home.join("library/application support/IO.GITHUB.V9N8.PUPPETEER/x")));
}

#[cfg(unix)]
#[test]
fn the_data_volume_firmlink_is_the_same_place() {
    let fx = Fixture::new();
    let aliased = Path::new(DATA_VOLUME).join(fx.home.join(".ssh/id_ed25519").strip_prefix("/").unwrap());
    // By name, whether or not the alias exists on this machine.
    assert!(fx.policy.denies(&aliased), "{}", aliased.display());
    assert_eq!(strip_data_volume(&aliased), fx.home.join(".ssh/id_ed25519"));
    // And through the real alias, where there is one (macOS).
    if aliased.exists() {
        assert!(fx.policy.check(&aliased.to_string_lossy()).is_err());
    }
}

#[cfg(unix)]
#[test]
fn stores_are_matched_by_identity_too() {
    let fx = Fixture::new();
    // A second name for HOME the policy was not built with (a bind mount /
    // firmlink stand-in): identity still finds `.aws` above the file.
    let alias = fx.root.join("alias-home");
    std::os::unix::fs::symlink(&fx.home, &alias).unwrap();
    let via_alias = alias.join(".aws/credentials");
    assert!(fx.policy.denies_by_id(&via_alias));
    // Allowed parts win when they are closer.
    assert!(!fx.policy.denies_by_id(&alias.join(".codex/sessions/2026/r.jsonl")));
    assert!(fx.policy.denies_by_id(&alias.join(".codex/auth.json")));
    // App-data exceptions: Slack downloads stay readable.
    let app = fx.home.join("Library/Application Support/io.github.v9n8.puppeteer");
    fs::create_dir_all(app.join("slack-threads/t1")).unwrap();
    fs::write(app.join("slack-threads/t1/a.png"), b"x").unwrap();
    fs::create_dir_all(app.join("pastes/r1")).unwrap();
    fs::write(app.join("pastes/r1/paste-1.txt"), b"x").unwrap();
    let policy = SecretPaths::new(Some(&fx.home), Some(&app));
    assert!(policy.check(&app.join("slack-threads/t1/a.png").to_string_lossy()).is_ok());
    assert!(policy.check(&app.join("pastes/r1/paste-1.txt").to_string_lossy()).is_ok());
    assert!(policy.check(&app.join("server-keys/k").to_string_lossy()).is_err());
}

#[cfg(unix)]
#[test]
fn symlinks_into_a_store_are_refused() {
    let fx = Fixture::new();
    let link = fx.home.join("proj/innocent.txt");
    std::os::unix::fs::symlink(fx.home.join(".ssh/id_ed25519"), &link).unwrap();
    assert!(fx.policy.check(&link.to_string_lossy()).is_err());
    // A linked directory too.
    let dir_link = fx.home.join("proj/keys");
    std::os::unix::fs::symlink(fx.home.join("Library/Application Support/io.github.v9n8.puppeteer"), &dir_link).unwrap();
    assert!(fx.policy.check(&fx.p("proj/keys/server-keys/k")).is_err());
    // A store that is itself a link elsewhere is matched at its target.
    let real_aws = fx.root.join("elsewhere-aws");
    fs::create_dir_all(&real_aws).unwrap();
    fs::write(real_aws.join("credentials"), b"x").unwrap();
    fs::remove_dir_all(fx.home.join(".aws")).unwrap();
    std::os::unix::fs::symlink(&real_aws, fx.home.join(".aws")).unwrap();
    let policy = SecretPaths::new(Some(&fx.home), None);
    assert!(policy.check(&real_aws.join("credentials").to_string_lossy()).is_err());
    assert!(policy.check(&fx.p(".aws/credentials")).is_err());
}

#[test]
fn hard_links_to_a_credential_file_are_refused() {
    // A second name in a project: only the file's identity (inode / Windows
    // file id) gives it away.
    let fx = Fixture::new();
    let link = fx.home.join("proj").join("netrc-copy");
    fs::hard_link(fx.home.join(".netrc"), &link).unwrap();
    assert!(fx.policy.check(&link.to_string_lossy()).is_err());
    assert!(FileId::of(&link).is_some());
    assert_eq!(FileId::of(&link), FileId::of(&fx.home.join(".netrc")));
    assert_ne!(FileId::of(&link), FileId::of(&fx.home.join("proj/src/main.rs")));
}

#[test]
fn stores_of_every_os_are_not_readable() {
    let fx = Fixture::new();
    let stores = [
        "Library/Application Support/glab-cli/config.yml",
        ".local/share/keyrings/login.keyring",
        ".local/share/kwalletd/kdewallet.kwl",
        "AppData/Roaming/Microsoft/Credentials/DFBE70A7",
        "AppData/Local/Microsoft/Credentials/DFBE70A7",
        "AppData/Local/Microsoft/Vault/4BF4C442/policy.vpol",
        "AppData/Roaming/Microsoft/Protect/S-1-5-21-1/a1b2",
        "AppData/Roaming/Microsoft/Crypto/RSA/S-1-5-21-1/k",
        "AppData/Roaming/GitHub CLI/hosts.yml",
        "AppData/Local/glab-cli/config.yml",
        "AppData/Roaming/gcloud/credentials.db",
        "AppData/Roaming/gnupg/private-keys-v1.d/k.key",
        "AppData/Local/gnupg/private-keys-v1.d/k.key",
    ];
    let open = [".local/share/other/x", "AppData/Roaming/Code/User/settings.json", "AppData/Local/Temp/t"];
    for rel in stores.iter().chain(&open) {
        let path = join_rel(&fx.home, rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"x").unwrap();
    }
    let policy = SecretPaths::new(Some(&fx.home), None);
    for rel in stores {
        let err = policy.check(&fx.p(rel)).unwrap_err();
        assert!(err.starts_with("permission denied"), "{rel}: {err}");
    }
    for rel in open {
        policy.check(&fx.p(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
    }
}

#[test]
fn other_homes_are_matched_by_name() {
    let fx = Fixture::new();
    // A Windows disk mounted anywhere: same names on every OS.
    assert!(fx.policy.denies(Path::new("/mnt/c/Users/bob/AppData/Roaming/Microsoft/Protect/S-1/k")));
    assert!(fx.policy.denies(Path::new("/mnt/c/Users/bob/.ssh/id_rsa")));
    assert!(!fx.policy.denies(Path::new("/mnt/c/Users/bob/AppData/Roaming/Code/x")));
    assert!(fx.policy.denies(Path::new("/Users/other/.vault-token")));
    assert!(fx.policy.denies(Path::new("/Users/other/.terraform.d/credentials.tfrc.json")));
    // Linux homes and the app data of Linux / Windows: not on macOS, as before.
    let linux_home = Path::new("/media/me/disk/home/bob/.ssh/id_rsa");
    let linux_app = Path::new("/media/me/disk/home/bob/.local/share/io.github.v9n8.puppeteer/k");
    let windows_app = Path::new("/mnt/c/Users/bob/AppData/Local/io.github.v9n8.puppeteer/EBWebView/x");
    let elsewhere = !cfg!(target_os = "macos");
    assert_eq!(fx.policy.denies(linux_home), elsewhere);
    assert_eq!(fx.policy.denies(linux_app), elsewhere);
    assert_eq!(fx.policy.denies(windows_app), elsewhere);
    assert!(fx.policy.denies(Path::new("/Volumes/x/Users/bob/Library/Application Support/io.github.v9n8.puppeteer/k")));
}

/// Windows: the webview's data sits in the local app data dir.
#[cfg(windows)]
#[test]
fn the_local_app_data_dir_is_a_store() {
    let fx = Fixture::new();
    let ebw = join_rel(&fx.home, "AppData/Local/io.github.v9n8.puppeteer/EBWebView");
    fs::create_dir_all(&ebw).unwrap();
    fs::write(ebw.join("Cookies"), b"x").unwrap();
    assert!(fx.policy.check(&ebw.join("Cookies").to_string_lossy()).is_err());
}

/// The code index of the `puppeteer` MCP server (JS) keeps its own copy of
/// the stores it never reads: a store added here must be added there.
#[test]
fn code_index_denies_the_same_stores() {
    let js = include_str!("../../../sidecar-mcp/lib/code-index.mjs");
    let list = js.split("const SECRET_HOME_DIRS = [").nth(1).and_then(|r| r.split("];").next()).unwrap();
    let dirs: Vec<&str> =
        list.split(',').map(|d| d.trim().trim_matches('\'')).filter(|d| !d.is_empty()).collect();
    assert_eq!(dirs, SECRET_HOME_DIRS);
    assert!(js.contains(&format!("const APP_ID_PREFIX = '{APP_ID_PREFIX}';")));
}

/// The four Puppeteer roots under a temp HOME (both home roots, both builds' legacy app
/// data), each holding a `data.db`, a secret and the parts a remote may read when active.
struct RootsFixture {
    _tree: crate::data_root::test_support::TempTree,
    home: PathBuf,
    prod: PathBuf,
    dev: PathBuf,
}

impl RootsFixture {
    fn new() -> Self {
        let tree = crate::data_root::test_support::TempTree::new("guard-roots");
        let (home, prod, dev) = crate::data_root::test_support::legacy_fixture(tree.path());
        let fx = RootsFixture { home, prod, dev, _tree: tree };
        for root in fx.all() {
            for rel in ["data.db", "x", "claude-accounts/a1/.credentials.json", "logs/puppeteer.log", "slack-threads/f", "pastes/f"] {
                let file = root.join(rel);
                fs::create_dir_all(file.parent().unwrap()).unwrap();
                fs::write(&file, b"x").unwrap();
            }
        }
        fs::create_dir_all(fx.home.join("proj")).unwrap();
        fx
    }

    fn release(&self) -> PathBuf {
        self.home.join(crate::data_root::RELEASE_ROOT)
    }

    fn debug(&self) -> PathBuf {
        self.home.join(crate::data_root::DEBUG_ROOT)
    }

    fn all(&self) -> [PathBuf; 4] {
        [self.release(), self.debug(), self.prod.clone(), self.dev.clone()]
    }

    /// Both legacy layouts, and both home layouts.
    fn layouts(&self) -> [crate::data_root::DataRoot; 4] {
        use crate::data_root::DataRoot;
        [
            DataRoot::legacy(self.prod.clone()),
            DataRoot::legacy(self.dev.clone()),
            DataRoot::home(self.release(), self.prod.clone()),
            DataRoot::home(self.debug(), self.dev.clone()),
        ]
    }
}

const READABLE_PARTS: [&str; 3] = ["logs/puppeteer.log", "slack-threads/f", "pastes/f"];

#[test]
fn every_puppeteer_root_is_denied_in_every_layout() {
    let fx = RootsFixture::new();
    for root in fx.layouts() {
        let policy = SecretPaths::with_data_root(Some(&fx.home), &root);
        let case = format!("{:?} {}", root.layout(), root.root().display());
        for denied in [fx.release().join("x"), fx.debug().join("x"), fx.prod.join("data.db"), fx.dev.join("data.db")] {
            assert!(policy.check(&denied.to_string_lossy()).unwrap_err().starts_with("permission denied"), "{case}: {}", denied.display());
        }
        for store in fx.all() {
            let creds = store.join("claude-accounts/a1/.credentials.json");
            assert!(policy.check(&creds.to_string_lossy()).is_err(), "{case}: {}", creds.display());
        }
    }
}

#[test]
fn only_the_active_roots_logs_slack_files_and_pastes_are_readable() {
    let fx = RootsFixture::new();
    for root in fx.layouts() {
        let policy = SecretPaths::with_data_root(Some(&fx.home), &root);
        let case = format!("{:?} {}", root.layout(), root.root().display());
        for store in fx.all() {
            let active = store == root.root();
            for rel in READABLE_PARTS {
                let path = store.join(rel);
                assert_eq!(policy.check(&path.to_string_lossy()).is_ok(), active, "{case}: {}", path.display());
            }
        }
    }
}

#[test]
fn a_remote_desktop_writes_under_no_puppeteer_root() {
    use crate::remote::fs_policy::{read_only_data_dirs, RemoteFs, Roots};
    let fx = RootsFixture::new();
    for root in fx.layouts() {
        let policy = SecretPaths::with_data_root(Some(&fx.home), &root);
        let roots = Roots { writable: vec![fx.home.clone()], read_only: read_only_data_dirs(&root), ..Roots::default() };
        let fs = RemoteFs::new(roots, Some(&fx.home), policy);
        let case = format!("{:?} {}", root.layout(), root.root().display());
        assert!(fs.write(&fx.home.join("proj/new.txt")).is_ok(), "{case}: HOME stays writable");
        for store in fx.all() {
            for rel in ["x", "new.txt", "data.db"].into_iter().chain(READABLE_PARTS) {
                let path = store.join(rel);
                assert!(fs.write(&path).is_err(), "{case}: {}", path.display());
            }
        }
        for rel in READABLE_PARTS {
            assert!(fs.read(&root.root().join(rel)).is_ok(), "{case}: {rel}");
        }
    }
}

/// The projects store (JS) refuses a project inside a credential store: its list is a copy of
/// the Rust one (a store added here must be added there) and holds both home roots.
#[test]
fn projects_store_denies_the_same_stores() {
    let js = include_str!("../../../sidecar-mcp/lib/projects-store.mjs");
    let list = js.split("const SECRET_HOME_DIRS = [").nth(1).and_then(|r| r.split("];").next()).unwrap();
    let dirs: Vec<&str> =
        list.split(',').map(|d| d.trim().trim_matches('\'')).filter(|d| !d.is_empty()).collect();
    assert_eq!(dirs, SECRET_HOME_DIRS);
    for root in [crate::data_root::RELEASE_ROOT, crate::data_root::DEBUG_ROOT] {
        assert!(dirs.contains(&root) && SECRET_HOME_DIRS.contains(&root), "{root}");
    }
}
