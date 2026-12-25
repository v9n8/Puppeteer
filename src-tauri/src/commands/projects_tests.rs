use super::{
    parse_remote_url, resolve_terminal_app, terminal_launches, windows_chrome_launch, windows_vscode_command,
    TerminalLaunch,
};

#[test]
fn parses_github_https_and_scp_remotes() {
    let https = parse_remote_url("https://github.com/acme/widget.git").unwrap();
    assert_eq!(https.provider, "github");
    assert_eq!(https.github_owner.as_deref(), Some("acme"));
    assert_eq!(https.github_repo.as_deref(), Some("widget"));

    let scp = parse_remote_url("git@github.com:acme/widget.git").unwrap();
    assert_eq!(scp.provider, "github");
    assert_eq!(scp.github_owner.as_deref(), Some("acme"));
    assert_eq!(scp.github_repo.as_deref(), Some("widget"));
}

#[test]
fn parses_gitlab_remotes_keeping_nested_groups() {
    let https = parse_remote_url("https://gitlab.com/group/sub/widget.git").unwrap();
    assert_eq!(https.provider, "gitlab");
    assert_eq!(https.gitlab_project_path.as_deref(), Some("group/sub/widget"));
    assert!(https.github_owner.is_none());

    let scp = parse_remote_url("git@gitlab.example.com:group/widget.git").unwrap();
    assert_eq!(scp.provider, "gitlab");
    assert_eq!(scp.gitlab_project_path.as_deref(), Some("group/widget"));
}

#[test]
fn ignores_unknown_hosts_and_incomplete_urls() {
    assert!(parse_remote_url("https://bitbucket.org/acme/widget.git").is_none());
    assert!(parse_remote_url("https://github.com/acme").is_none());
    assert!(parse_remote_url("").is_none());
}

#[test]
fn terminal_app_falls_back_to_the_os_default() {
    assert_eq!(resolve_terminal_app("macos", "iterm"), "iterm");
    assert_eq!(resolve_terminal_app("macos", "wt"), "terminal");
    // A Mac backup restored on Windows / Linux.
    assert_eq!(resolve_terminal_app("windows", "iterm"), "powershell");
    assert_eq!(resolve_terminal_app("windows", "terminal"), "powershell");
    assert_eq!(resolve_terminal_app("windows", "cmd"), "cmd");
    assert_eq!(resolve_terminal_app("linux", "iterm"), "auto");
    assert_eq!(resolve_terminal_app("linux", ""), "auto");
    assert_eq!(resolve_terminal_app("linux", "konsole"), "konsole");
}

fn launch(program: &'static str, args: &[&str], cwd: &str, new_console: bool) -> TerminalLaunch {
    TerminalLaunch { program, args: args.iter().map(|a| a.to_string()).collect(), cwd: cwd.to_string(), new_console }
}

#[test]
fn windows_terminals_get_the_folder_as_an_argument_or_cwd() {
    let dir = r"C:\Users\me\My Project & 'x' $(y)";
    assert_eq!(terminal_launches("windows", "wt", dir).unwrap(), vec![launch("wt.exe", &["-d", dir], dir, false)]);
    assert_eq!(terminal_launches("windows", "powershell", dir).unwrap(), vec![launch("powershell.exe", &[], dir, true)]);
    assert_eq!(terminal_launches("windows", "cmd", dir).unwrap(), vec![launch("cmd.exe", &[], dir, true)]);
    // A canonical path loses its `\\?\` prefix; a UNC share keeps it.
    assert_eq!(terminal_launches("windows", "wt", r"\\?\C:\p").unwrap(), vec![launch("wt.exe", &["-d", r"C:\p"], r"C:\p", false)]);
    assert_eq!(terminal_launches("windows", "cmd", r"\\?\UNC\srv\share").unwrap()[0].cwd, r"\\?\UNC\srv\share");
    // `wt` would split the path at `;` into two commands.
    assert!(terminal_launches("windows", "wt", r"C:\a;b").is_err());
    assert!(terminal_launches("windows", "cmd", r"C:\a;b").is_ok());
}

#[test]
fn linux_terminals_get_the_folder_as_one_argument() {
    let dir = "/home/me/a b;$(rm -rf ~)";
    assert_eq!(
        terminal_launches("linux", "gnome-terminal", dir).unwrap(),
        vec![launch("gnome-terminal", &["--working-directory=/home/me/a b;$(rm -rf ~)"], dir, false)]
    );
    assert_eq!(terminal_launches("linux", "konsole", dir).unwrap(), vec![launch("konsole", &["--workdir", dir], dir, false)]);
    assert_eq!(terminal_launches("linux", "xterm", dir).unwrap(), vec![launch("xterm", &[], dir, false)]);
    let auto: Vec<_> = terminal_launches("linux", "auto", dir).unwrap().into_iter().map(|l| l.program).collect();
    assert_eq!(auto, ["x-terminal-emulator", "gnome-terminal", "konsole", "xfce4-terminal", "xterm"]);
    // Only Windows has the `\\?\` prefix.
    assert_eq!(terminal_launches("linux", "xterm", r"\\?\C:\p").unwrap()[0].cwd, r"\\?\C:\p");
}

#[test]
fn windows_vscode_runs_its_launcher_not_cmd() {
    let path = r"C:\repo\x&calc";
    let file = r"C:\repo\%PATH%^&notes.md";
    assert_eq!(windows_vscode_command(path, Some(file)), ("code.cmd", vec![path.to_string(), file.to_string()]));
    assert_eq!(windows_vscode_command(path, None), ("code.cmd", vec![path.to_string()]));
}

#[test]
fn windows_chrome_gets_the_path_as_one_quoted_parameter() {
    assert_eq!(windows_chrome_launch(r"C:\repo\x&calc.html"), ("chrome", r#""C:\repo\x&calc.html""#.to_string()));
    assert_eq!(windows_chrome_launch(r"C:\My Site\%TEMP%.html"), ("chrome", r#""C:\My Site\%TEMP%.html""#.to_string()));
    // `C:\"` would read as an escaped quote, not the closing one.
    assert_eq!(windows_chrome_launch(r"C:\"), ("chrome", r#""C:\\""#.to_string()));
}

/// Two projects with three runs each in `sqlite::memory:`; `r2` and project `p2` in the trash.
async fn db_with_trash() -> crate::db::Db {
    let db = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    for sql in [
        "INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'a', '/a', 'c'), ('p2', 'b', '/b', 'c')",
        "INSERT INTO runs (id, project_id, type, created_at) VALUES \
             ('r1', 'p1', 'session', '2026-01-01'), ('r2', 'p1', 'session', '2026-01-02'), \
             ('r3', 'p1', 'session', '2026-01-03'), ('r4', 'p2', 'session', '2026-01-04')",
        "UPDATE runs SET deleted_at = 'd' WHERE id = 'r2'",
        "UPDATE projects SET deleted_at = 'd' WHERE id = 'p2'",
    ] {
        sqlx::query(sql).execute(&db).await.unwrap();
    }
    db
}

#[tokio::test]
async fn lists_leave_out_the_trash() {
    let db = db_with_trash().await;
    // Projects (sidebar, palette): the trashed project is gone, its count skips trashed runs.
    let projects = super::list_projects_inner(&db).await.unwrap();
    let got: Vec<(&str, i64, Option<&str>)> =
        projects.iter().map(|p| (p.id.as_str(), p.run_count, p.last_used_at.as_deref())).collect();
    assert_eq!(got, [("p1", 2, Some("2026-01-03"))]);
    // History (and the palette's sessions): the trashed run is gone.
    let runs = crate::commands::github::list_runs_inner(&db, "p1").await.unwrap();
    assert_eq!(runs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r3", "r1"]);
    // A lookup by id still reaches a trashed row (open, restore, purge).
    let path: String = sqlx::query_scalar("SELECT p.path FROM runs r JOIN projects p ON p.id = r.project_id WHERE r.id = 'r4'")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(path, "/b");
}

#[tokio::test]
async fn remote_lists_leave_out_the_trash() {
    let db = db_with_trash().await;
    let runs = crate::remote::forwarder::build_run_list(&db, None).await;
    assert_eq!(runs.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["r3", "r1"]);
    let projects = crate::remote::forwarder::build_project_list(&db).await;
    assert_eq!(projects.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p1"]);
    // The newest run is r4, but its project is in the trash.
    assert_eq!(crate::remote::agent::latest_run_id(&db).await.as_deref(), Some("r3"));
}
