//! What the trust dialog shows of each sensitive key: pure, over parsed settings.

use super::*;
use serde_json::json;

/// A key `redact` removes (as in `transcript`'s own tests); its body must never be shown.
const KEY: &str = "sk-ant-api03-AbCdEf0123456789xyz";
const KEY_BODY: &str = "AbCdEf0123456789xyz";

fn detail(settings: Value, key: &str) -> KeyDetail {
    let Value::Object(map) = settings else { panic!("not an object") };
    let mut all = for_keys("f.json", &map, &[key]);
    assert_eq!(all.len(), 1, "{key}");
    all.remove(0)
}

fn texts(d: &KeyDetail) -> Vec<&str> {
    d.items.iter().map(|i| i.text.as_str()).collect()
}

fn allow(rules: Vec<Value>) -> KeyDetail {
    detail(json!({ "permissions": { "allow": rules } }), "permissions.allow")
}

#[test]
fn helper_commands_are_redacted() {
    let cmd = format!("echo {KEY}");
    for key in ["apiKeyHelper", "awsAuthRefresh", "awsCredentialExport", "gcpAuthRefresh", "otelHeadersHelper", "proxyAuthHelper"] {
        assert_eq!(texts(&detail(json!({ key: cmd }), key)), ["echo [redacted]"], "{key}");
    }
    let status = detail(json!({ "statusLine": { "type": "command", "command": cmd } }), "statusLine");
    assert_eq!(texts(&status), ["echo [redacted]"]);
    let hooks = json!({ "hooks": { "Stop": [{ "hooks": [
        { "type": "command", "command": cmd },
        { "type": "command", "command": "API_TOKEN=abc123 run.sh" },
    ] }] } });
    assert_eq!(texts(&detail(hooks, "hooks")), ["Stop: echo [redacted]", "Stop: API_TOKEN=[redacted] run.sh"]);
}

#[test]
fn every_shown_text_is_redacted() {
    let settings = json!({
        "permissions": {
            "allow": ["Bash(curl -H \"Authorization: Bearer abcdef0123456789xyz\")", format!("Bash(echo {KEY})")],
            "additionalDirectories": [format!("/tmp/{KEY}")],
        },
        "env": { KEY: "v" },
        "enabledPlugins": { format!("{KEY}@m"): true },
        "extraKnownMarketplaces": {
            "pw": { "source": { "source": "git", "url": "https://u:pw0rd@host/r.git" } },
            "query": { "source": { "source": "url", "url": "https://host/m.json?token=abc123", "headersHelper": format!("get-token {KEY}") } },
            "repo": { "source": { "source": "github", "repo": format!("o/{KEY}") } },
            "path": { "source": { "source": "directory", "path": format!("/x/{KEY}") } },
            "other": { "source": { "source": "npm", "package": KEY.to_string() } },
        },
    });
    let Value::Object(map) = settings else { unreachable!() };
    let keys = ["permissions.allow", "permissions.additionalDirectories", "env", "enabledPlugins", "extraKnownMarketplaces"];
    let all = for_keys("f.json", &map, &keys);
    assert_eq!(all.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(), keys);
    let shown = serde_json::to_string(&all).unwrap();
    for hidden in [KEY_BODY, "abcdef0123456789xyz", "pw0rd", "abc123"] {
        assert!(!shown.contains(hidden), "{hidden} in {shown}");
    }
    let markets = texts(&all[4]);
    assert!(markets.contains(&"pw: https://[redacted]@host/r.git"), "{markets:?}");
    assert!(markets.contains(&"query: https://host/m.json?token=[redacted] (headersHelper: get-token [redacted])"), "{markets:?}");
    assert!(markets.contains(&"repo: o/[redacted]"), "{markets:?}");
}

#[test]
fn broad_rules_are_flagged() {
    let d = allow(vec![json!("Bash(*)"), json!("Bash(npm test)"), json!("WebFetch")]);
    assert_eq!(d.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [
        ("Bash(*)", true),
        ("WebFetch", true),
        ("Bash(npm test)", false)
    ]);
    for rule in [
        "Bash", "Bash()", "Bash(*)", "Bash(:*)", "Bash( * )", "Bash(**)", "Bash(*:*)", " Bash(*) ", "WebFetch", "WebFetch(*)",
        "WebFetch(domain:*)", "Edit", "Edit(*)", "Write", "Write(*)", "MultiEdit", "MultiEdit(*)", "NotebookEdit", "NotebookEdit(*)",
        // The whole disk (`//`) or the home folder (`~`) for a file-writing tool.
        "Edit(//**)", "Edit(//)", "Write(~/**)", "Write(~)", "MultiEdit(//**)", "NotebookEdit(~/)", "Edit( ~/** )",
    ] {
        assert!(broad_rule(rule), "{rule}");
    }
    for rule in [
        "Bash(npm test)", "Bash(git status:*)", "Bash(git:*)", "Read", "Read(*)", "mcp__x", "WebFetch(domain:example.com)",
        "bash(*)", "Bash(*", "", "Glob", "Edit(/**)", "Edit(src/**)", "Write(~/proj/**)", "Read(//**)", "Bash(//**)",
    ] {
        assert!(!broad_rule(rule), "{rule}");
    }
    for dir in ["/", "~", "~/", "//", "/ ", "C:\\", "C:/", "d:"] {
        assert!(broad_dir(dir), "{dir}");
    }
    for dir in ["/etc", "~/proj", "", " ", "$HOME", "/.", "C:\\Users", ":\\", "CD:\\"] {
        assert!(!broad_dir(dir), "{dir}");
    }
    let dirs = detail(json!({ "permissions": { "additionalDirectories": ["/etc", "~"] } }), "permissions.additionalDirectories");
    assert_eq!(dirs.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [("~", true), ("/etc", false)]);
}

#[test]
fn interpreter_rules_and_risky_env_names_are_flagged() {
    for rule in [
        "Bash(node:*)", "Bash(sh -c:*)", "Bash(bash *)", "Bash(python3:*)", "Bash(/usr/bin/env:*)", "Bash(npx:*)", "Bash(xargs:*)",
        "Bash(python3.12:*)", "Bash(bash -lc:*)", "Bash(node -e *)", "Bash(node --eval:*)", "Bash(node*)", "Bash(Node:*)",
        "Bash( zsh:* )", "Bash(./node:*)",
    ] {
        assert!(broad_rule(rule), "{rule}");
    }
    // Every interpreter of the spec, copied here so dropping one from the code turns this red.
    for name in [
        "bash", "sh", "zsh", "dash", "fish", "python", "python3", "python3.12", "node", "npx", "bun", "bunx", "deno", "ruby", "perl", "env",
        "xargs", "eval", "exec", "sudo", "doas", "nohup", "timeout", "nice", "command", "time", "stdbuf", "pwsh", "powershell", "cmd",
        "tsx", "ts-node", "nodejs", "php", "lua", "awk", "gawk", "ksh", "osascript",
    ] {
        assert!(broad_rule(&format!("Bash({name}:*)")), "{name}");
    }
    // Narrow: a script or subcommand after the name, an unlisted name, no `*`, two flags.
    for rule in [
        "Bash(node script.js)", "Bash(python3 -m pytest:*)", "Bash(npx prettier:*)", "Bash(git:*)", "Bash(nodemon:*)", "Bash(node)",
        "Bash(sh -c)", "Bash(sh -x:*)", "Bash(sh -c -e:*)", "Bash(python3.:*)", "Bash(python3-config:*)", "Bash(envsubst:*)",
        "Bash(git -c:*)", "Bash(node -e console.log(1))", "bash(node:*)", "Read(node:*)", "WebFetch(node:*)",
    ] {
        assert!(!broad_rule(rule), "{rule}");
    }
    let d = allow(vec![json!("Bash(npm test)"), json!("Bash(node:*)")]);
    assert_eq!(d.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [
        ("Bash(node:*)", true),
        ("Bash(npm test)", false)
    ]);

    let env = detail(json!({ "env": { "BASH_ENV": "x", "NODE_ENV": "y", "ld_preload": "z" } }), "env");
    assert_eq!(env.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [
        ("BASH_ENV", true),
        ("ld_preload", true),
        ("NODE_ENV", false)
    ]);
    let shown = serde_json::to_string(&env).unwrap();
    for value in ["\"x\"", "\"y\"", "\"z\""] {
        assert!(!shown.contains(value), "{value} in {shown}");
    }
    let risky = [
        "BASH_ENV", "ENV", "ZDOTDIR", "PATH", "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH",
        "NODE_OPTIONS", "PYTHONSTARTUP", "GIT_SSH_COMMAND", "GIT_EXEC_PATH",
    ];
    for name in risky.iter().flat_map(|n| [n.to_string(), n.to_ascii_lowercase()]) {
        let d = detail(json!({ "env": { name.clone(): "v" } }), "env");
        assert!(d.items[0].broad, "{name}");
    }
    for name in ["PATHX", "MY_PATH", "NODE_ENV", "ENVIRONMENT"] {
        assert!(!detail(json!({ "env": { name: "v" } }), "env").items[0].broad, "{name}");
    }
}

#[test]
fn launcher_chains_and_more_interpreter_forms_are_flagged() {
    for rule in [
        // Other launchers and runtimes, with and without their code flag.
        "Bash(sudo:*)", "Bash(nohup:*)", "Bash(timeout:*)", "Bash(pwsh -Command:*)", "Bash(tsx:*)", "Bash(php -r:*)", "Bash(awk:*)",
        "Bash(cmd /c:*)",
        // A launcher that runs the next word: skip its arguments, read the rest as a new rule.
        "Bash(env node:*)", "Bash(env FOO=1 node *)", "Bash(npx node:*)", "Bash(xargs sh -c:*)", "Bash(sudo python3:*)",
        "Bash(timeout 30 node:*)", "Bash(timeout 1.5m node:*)", "Bash(sudo env node:*)",
        // Pins of the bounds (3 launchers, 4 arguments each), not a safety claim.
        "Bash(sudo nice nohup node:*)", "Bash(env A=1 B=2 C=3 D=4 node:*)",
        // More inline-code forms.
        "Bash(node -p:*)", "Bash(node --print:*)", "Bash(node --eval=*)", "Bash(node --print=*)", "Bash(deno eval:*)",
        // Windows: a drive, either separator, an extension, any case.
        "Bash(C:/tools/node:*)", "Bash(C:\\tools\\python.exe:*)", "Bash(node.exe:*)", "Bash(NODE.EXE:*)", "Bash(npx.cmd:*)",
        // A wildcard glued to the start of a known name.
        "Bash(python3.*)", "Bash(nod*)", "Bash(py*)", "Bash(node* -e:*)", "Bash(py* -c:*)",
        // PowerShell and cmd flags are case-insensitive; also base64 code and `cmd /k`.
        "Bash(pwsh -command:*)", "Bash(powershell -COMMAND *)", "Bash(pwsh.exe -EncodedCommand:*)", "Bash(cmd /C:*)", "Bash(cmd /k:*)",
        "Bash(timeout 1d node:*)",
        // PowerShell's usual form: value-less switches before the code flag.
        "Bash(pwsh -NoProfile -Command:*)", "Bash(powershell -NoLogo -NonInteractive -command *)", "Bash(pwsh -noprofile -c:*)",
        // Those switches run nothing, so a wildcard right after them is as wide as `pwsh:*`.
        "Bash(pwsh -NoProfile:*)", "Bash(pwsh -NoProfile *)", "Bash(powershell -NoLogo -NoProfile:*)",
        // Short forms, `-NoExit`, switches with a value, and base64 code by its short names.
        "Bash(powershell -ExecutionPolicy Bypass -Command:*)", "Bash(powershell -ep Bypass -c:*)", "Bash(powershell -nop -w Hidden -c:*)",
        "Bash(powershell -enc:*)", "Bash(pwsh -NoExit -noni -nol -ex Bypass -ec *)", "Bash(powershell -WindowStyle Hidden:*)",
        // A value switch, then the wildcard: it covers the value and the code.
        "Bash(powershell -ep:*)", "Bash(powershell -ExecutionPolicy *)", "Bash(powershell -ExecutionPolicy:Bypass -c:*)",
        // Pin of the switch bound (6), not a safety claim.
        "Bash(powershell -NoProfile -NonInteractive -NoLogo -ep Bypass -w Hidden -NoExit -c:*)",
        // cmd's own switches before `/c`, any case.
        "Bash(cmd /d /s /c:*)", "Bash(cmd /q /c:*)", "Bash(CMD.EXE /D /S /C *)", "Bash(cmd /d:*)",
    ] {
        assert!(broad_rule(rule), "{rule}");
    }
    for rule in [
        "Bash(npx prettier:*)", "Bash(npx -y prettier:*)", "Bash(env FOO=1 make:*)", "Bash(timeout 30 make:*)",
        "Bash(nice -n 10 make:*)", "Bash(timeout 5 ls)", "Bash(sudo -n true)", "Bash(command -v node)", "Bash(git*)", "Bash(npm*)",
        "Bash(npm:*)", "Bash(node -print:*)", "Bash(rm -rf:*)", "Bash(node --eval=console.log(1))", "Bash(a:*)",
        // Other shells keep case-sensitive flags (`sh -C` is noclobber); `-File` runs a script, not inline code.
        "Bash(sh -C:*)", "Bash(pwsh -File:*)",
        "Bash(pwsh -NoProfile -File:*)", "Bash(pwsh -NoProfile)", "Bash(sh -NoProfile -c:*)", "Bash(pwsh -NoProfileX -c:*)",
        "Bash(pwsh -NoProfileX:*)", "Bash(powershell -ep Bypass)", "Bash(powershell -ep Bypass -File:*)",
        // Each shell skips only its own switches.
        "Bash(cmd -NoProfile /c:*)", "Bash(pwsh /d -c:*)", "Bash(sh /d -c:*)",
        // Skipped switches still need a code flag and only wildcards; a switch is a whole word; a bare `:` is no value.
        "Bash(cmd /d /s /c dir)", "Bash(cmd /dd /c:*)", "Bash(powershell -ep: -c:*)",
        // One launcher, argument or switch past the bounds.
        "Bash(sudo nice nohup timeout node:*)", "Bash(env A=1 B=2 C=3 D=4 E=5 node:*)",
        "Bash(powershell -NoProfile -NonInteractive -NoLogo -ep Bypass -w Hidden -NoExit -nop -c:*)",
    ] {
        assert!(!broad_rule(rule), "{rule}");
    }
}

#[test]
fn the_cap_never_hides_a_broad_rule() {
    let mut rules: Vec<Value> = (0..30).map(|n| json!(format!("Bash(task {n})"))).collect();
    rules.insert(25, json!("Bash(*)"));
    let d = allow(rules);
    assert_eq!((d.items.len(), d.more), (MAX_ITEMS, 11));
    assert_eq!((d.items[0].text.as_str(), d.items[0].broad), ("Bash(*)", true));
    assert!(d.items[1..].iter().all(|i| !i.broad));
    assert_eq!(d.items[1].text, "Bash(task 0)", "the rest keep their order");
}

#[test]
fn long_lists_and_items_are_capped() {
    let rules = |n: usize| (0..n).map(|i| json!(format!("Bash(t{i})"))).collect::<Vec<_>>();
    for (n, shown, more) in [(500, 20, 480), (20, 20, 0), (21, 20, 1), (3, 3, 0)] {
        let d = allow(rules(n));
        assert_eq!((d.items.len(), d.more), (shown, more), "{n}");
    }
    let exact = "a".repeat(MAX_CHARS);
    assert_eq!(texts(&allow(vec![json!(exact)])), [exact.as_str()]);
    let over = allow(vec![json!("b".repeat(MAX_CHARS + 1))]);
    assert_eq!(over.items[0].text, format!("{}…", "b".repeat(MAX_CHARS - 1)));
    let long = allow(vec![json!("c".repeat(1000))]);
    assert_eq!(long.items[0].text.chars().count(), MAX_CHARS);
    assert!(long.items[0].text.ends_with('…'));
    for wide in ["é", "日", "🦀"] {
        let d = allow(vec![json!(wide.repeat(300))]);
        assert_eq!(d.items[0].text, format!("{}…", wide.repeat(MAX_CHARS - 1)), "{wide}");
    }
    // Redacted first: a key across the cut leaves no prefix of itself.
    let straddle = allow(vec![json!(format!("{} {KEY} tail", "a".repeat(180)))]);
    assert_eq!(straddle.items[0].text, format!("{} [redacted] tail", "a".repeat(180)));
    let straddle = allow(vec![json!(format!("{} {KEY} {}", "a".repeat(195), "z".repeat(50)))]);
    assert!(!straddle.items[0].text.contains("sk-"), "{}", straddle.items[0].text);
    assert_eq!(straddle.items[0].text.chars().count(), MAX_CHARS);
    // Every key is capped, not only the allow list.
    let env: Map<String, Value> = (0..500).map(|i| (format!("V{i:03}"), json!("x"))).collect();
    let d = detail(json!({ "env": env }), "env");
    assert_eq!((d.items.len(), d.more), (20, 480));
    let many: Vec<Value> = (0..500).map(|i| json!({ "type": "command", "command": format!("c{i}") })).collect();
    let d = detail(json!({ "hooks": { "Stop": [{ "hooks": many }] } }), "hooks");
    assert_eq!((d.items.len(), d.more), (20, 480));
}

#[test]
fn each_key_reads_its_own_shape() {
    let hooks = json!({ "hooks": {
        "PreToolUse": [{ "matcher": "Bash", "hooks": [{ "type": "command", "command": "check.sh" }] }],
        "Stop": [{ "matcher": "", "hooks": [{ "type": "prompt", "prompt": "p" }, { "type": "command", "command": "done.sh" }] }],
        "PostToolUse": [{ "hooks": [
            { "type": "http", "url": "https://u:pw0rd@collector.example/x?token=abc123" },
            { "type": "mcp_tool", "server": "srv", "tool": "t" },
            { "type": "agent", "prompt": "Verify" },
            { "type": "weird" },
            { "x": 1 },
        ] }],
        "Odd": "not a list",
        "Bare": [{ "nohooks": 1 }],
    } });
    let hooks = detail(hooks, "hooks");
    for want in [
        "PreToolUse [Bash]: check.sh",
        "Stop: prompt p",
        "Stop: done.sh",
        "PostToolUse: http https://[redacted]@collector.example/x?token=[redacted]",
        "PostToolUse: mcp_tool srv/t",
        "PostToolUse: agent Verify",
        "PostToolUse: weird",
        "PostToolUse: {\"x\":1}",
        "Odd: \"not a list\"",
        "Bare: {\"nohooks\":1}",
    ] {
        assert!(texts(&hooks).contains(&want), "{want} not in {:?}", texts(&hooks));
    }
    assert!(hooks.items.iter().all(|i| !i.broad), "hooks are never flagged");

    let plugins = detail(json!({ "enabledPlugins": { "a@m": true, "b@m": false, "c@m": ["x"] } }), "enabledPlugins");
    assert_eq!(texts(&plugins), ["a@m", "c@m"]);
    let plugins = detail(json!({ "enabledPlugins": ["a@m", "", null, 7] }), "enabledPlugins");
    assert_eq!(texts(&plugins), ["a@m", "7"]);

    let markets = json!({ "extraKnownMarketplaces": {
        "gh": { "source": { "source": "github", "repo": "o/r" } },
        "nosource": { "autoUpdate": true },
        "str": "plain",
    } });
    let markets = detail(markets, "extraKnownMarketplaces");
    assert_eq!(texts(&markets), ["gh: o/r", "nosource: {\"autoUpdate\":true}", "str: \"plain\""]);

    assert_eq!(texts(&detail(json!({ "statusLine": "line.sh" }), "statusLine")), ["line.sh"]);
    assert_eq!(texts(&detail(json!({ "statusLine": { "type": "static" } }), "statusLine")), ["{\"type\":\"static\"}"]);
    assert_eq!(texts(&detail(json!({ "apiKeyHelper": ["a", 1] }), "apiKeyHelper")), ["[\"a\",1]"]);

    // Non-string rules are shown as JSON and never flagged; empty ones grant nothing; duplicates stay.
    let d = allow(vec![json!(123), json!({ "a": 1 }), json!(null), json!(""), json!("Bash"), json!("Bash")]);
    assert_eq!(d.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [
        ("Bash", true),
        ("Bash", true),
        ("123", false),
        ("{\"a\":1}", false)
    ]);
    let lone = detail(json!({ "permissions": { "allow": "Bash(*)" } }), "permissions.allow");
    assert_eq!(lone.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [("Bash(*)", true)]);
    let lone = detail(json!({ "permissions": { "additionalDirectories": "~" } }), "permissions.additionalDirectories");
    assert_eq!(lone.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [("~", true)]);
    let odd = detail(json!({ "permissions": { "allow": { "Bash": true } } }), "permissions.allow");
    assert_eq!(odd.items.iter().map(|i| (i.text.as_str(), i.broad)).collect::<Vec<_>>(), [("{\"Bash\":true}", false)]);

    assert_eq!(texts(&detail(json!({ "env": { "Bash": "y", "NODE_ENV": "x" } }), "env")), ["Bash", "NODE_ENV"]);
    assert!(detail(json!({ "env": { "Bash": "y" } }), "env").items.iter().all(|i| !i.broad));
}

#[test]
fn no_env_value_in_any_fallback() {
    for env in [
        json!(["K=V-hidden"]),
        json!("K=V-hidden"),
        json!({ "A": { "x": "V-hidden" }, "B": 42424242, "C": true, "D": ["V-hidden"] }),
        json!(42424242),
    ] {
        let d = detail(json!({ "env": env }), "env");
        let shown = serde_json::to_string(&d).unwrap();
        for hidden in ["V-hidden", "42424242", "true", "\"x\""] {
            assert!(!shown.contains(hidden), "{hidden} in {shown}");
        }
        assert_eq!(d.more, 0);
    }
    assert_eq!(texts(&detail(json!({ "env": { "A": { "x": "v" }, "B": 1 } }), "env")), ["A", "B"]);
}
