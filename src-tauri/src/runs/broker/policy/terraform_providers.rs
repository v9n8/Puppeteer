//! Terraform providers outside the allowlist. A provider is a binary that
//! terraform starts with the linked cloud credentials in its env, so a
//! provider-running command that is otherwise allowed asks when the config
//! (scanned app-side, `exec/tf_scan.rs`) or the argv can pull in a provider
//! other than `hashicorp/<type>` on the Terraform / OpenTofu registry, or when
//! that could not be checked. Pure, like the rest of the policy.
//!
//! One prompt names every cause: `<external code>; <providers>; <binaries>;
//! <unchecked>` plus one ` — needs confirmation`. The external-code part alone
//! keeps its old text; `approver/reason.rs` reads the parts back for the UI.
//! Provider binaries the app did not install (`exec/tf_packages.rs`) are also
//! named in a prompt the policy already asks for (`apply`, `destroy` …), so
//! the person approving it knows.

use super::{ask, escalate_terraform_external_code, split_argv, PolicyDecision};

const NEEDS: &str = " — needs confirmation";
pub const PROVIDERS_PREFIX: &str = "terraform uses providers outside the allowlist: ";
pub const UNCHECKED_PREFIX: &str = "terraform could not check the providers (";
pub const BINARIES_PREFIX: &str = "terraform provider binaries not installed by the app: ";
/// Names shown in the prompt; more would only lengthen it.
const SHOWN: usize = 5;

/// What the app-side scan found (`terraform-scan-cli.mjs`).
pub struct TfFindings<'a> {
    pub external: bool,
    pub hits: &'a [String],
    pub providers: &'a [String],
    /// Labels of installed packages the app does not know.
    pub binaries: &'a [String],
    pub unchecked: &'a [String],
}

/// Subcommands that may start or install a provider. `output` and `metadata`
/// are in to be safe; `fmt`, `version`, `get`, `modules`, `state list` and
/// `workspace` only read config or state.
pub fn runs_providers(argv: &[String]) -> bool {
    let (pos, _flags) = split_argv(argv);
    match pos.first().map(String::as_str) {
        Some("init" | "plan" | "validate" | "console" | "providers" | "graph" | "show" | "output" | "metadata") => true,
        Some("state") => pos.get(1).map(String::as_str) == Some("show"),
        _ => false,
    }
}

/// Subcommands that start providers whatever the policy decided: the
/// provider-running ones plus those it always asks for.
fn starts_providers(argv: &[String]) -> bool {
    let (pos, _flags) = split_argv(argv);
    runs_providers(argv) || matches!(pos.first().map(String::as_str), Some("apply" | "destroy" | "import" | "refresh" | "test"))
}

/// Whether the installed provider packages must be checked: an Allow may
/// become an Ask, and an Ask must name them. A Deny runs nothing.
pub fn needs_package_check(decision: &PolicyDecision, argv: &[String]) -> bool {
    !matches!(decision, PolicyDecision::Deny { .. }) && starts_providers(argv)
}

pub fn is_init(argv: &[String]) -> bool {
    split_argv(argv).0.first().map(String::as_str) == Some("init")
}

/// Whether the app must scan before deciding: only an Allow can still turn
/// into an Ask, and only for a provider-running command (which includes the
/// external-code scan's `plan` / `validate` / `console`).
pub fn needs_scan(decision: &PolicyDecision, argv: &[String]) -> bool {
    *decision == PolicyDecision::Allow && runs_providers(argv)
}

/// Provider sources named by the argv alone: `-plugin-dir` (any form, the
/// value is not checked) and `-from-module` (a module that is not here yet).
fn argv_items(argv: &[String]) -> Vec<String> {
    let mut items = Vec::new();
    let mut args = argv.iter();
    while let Some(a) = args.next() {
        let Some(flag) = a.strip_prefix('-').map(|f| f.strip_prefix('-').unwrap_or(f)) else {
            continue;
        };
        if flag == "plugin-dir" || flag.starts_with("plugin-dir=") {
            items.push("local plugin dir (-plugin-dir)".to_string());
        } else if flag == "from-module" {
            let src = args.next().map(String::as_str).unwrap_or_default();
            items.push(format!("unknown (remote module {src})"));
        } else if let Some(src) = flag.strip_prefix("from-module=") {
            items.push(format!("unknown (remote module {src})"));
        }
    }
    items
}

/// Printable, at most 120 chars; shared with the external-code hit list. Names
/// come from the repo, so invisible and bidi format chars go too: they could make
/// `hashicorp\u{200b}/aws` read as `hashicorp/aws` or reverse the line.
pub(super) fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && !is_invisible(*c)).take(120).collect()
}

pub(crate) fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
            | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}'
    )
}

/// `file:kind` → `kind in file`.
pub(super) fn file_kind(label: String) -> String {
    match label.rsplit_once(':') {
        Some((file, kind)) if !file.is_empty() => format!("{kind} in {file}"),
        _ => label,
    }
}

/// The first `SHOWN` distinct items.
fn shown(items: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for item in items {
        if out.len() == SHOWN {
            break;
        }
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// The binaries and unchecked pieces.
fn package_parts(found: &TfFindings, parts: &mut Vec<String>) {
    let names = shown(found.binaries.iter().map(|s| clean(s)));
    if !names.is_empty() {
        parts.push(format!("{BINARIES_PREFIX}{}", names.join(", ")));
    }
    let unchecked = shown(found.unchecked.iter().map(|u| file_kind(clean(u))));
    if !unchecked.is_empty() {
        parts.push(format!("{UNCHECKED_PREFIX}{})", unchecked.join(", ")));
    }
}

/// Escalate an `Allow` to one `Ask` naming external code (see
/// `escalate_terraform_external_code`), providers outside the allowlist,
/// unknown provider binaries and what could not be checked. An `Ask` of a
/// command that starts providers gets the last two appended; any other
/// decision is returned unchanged.
pub fn escalate(decision: PolicyDecision, argv: &[String], found: &TfFindings) -> PolicyDecision {
    match decision {
        PolicyDecision::Allow => {}
        PolicyDecision::Ask { reason } if starts_providers(argv) => {
            let mut parts = vec![reason.strip_suffix(NEEDS).unwrap_or(&reason).to_string()];
            package_parts(found, &mut parts);
            if parts.len() == 1 {
                return PolicyDecision::Ask { reason };
            }
            return ask(&format!("{}{NEEDS}", parts.join("; ")));
        }
        other => return other,
    }
    let mut parts = Vec::new();
    if let PolicyDecision::Ask { reason } =
        escalate_terraform_external_code(PolicyDecision::Allow, argv, found.external, found.hits)
    {
        parts.push(reason.strip_suffix(NEEDS).unwrap_or(&reason).to_string());
    }
    if runs_providers(argv) {
        let names = shown(argv_items(argv).iter().chain(found.providers).map(|s| clean(s)));
        if !names.is_empty() {
            parts.push(format!("{PROVIDERS_PREFIX}{}", names.join(", ")));
        }
        package_parts(found, &mut parts);
    }
    if parts.is_empty() {
        return decision;
    }
    ask(&format!("{}{NEEDS}", parts.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::super::evaluate_policy;
    use super::*;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    fn strings(parts: &[&str]) -> Vec<String> {
        argv(parts)
    }

    fn found<'a>(hits: &'a [String], providers: &'a [String], unchecked: &'a [String]) -> TfFindings<'a> {
        TfFindings { external: !hits.is_empty(), hits, providers, binaries: &[], unchecked }
    }

    fn reason(d: PolicyDecision) -> String {
        match d {
            PolicyDecision::Ask { reason } => reason,
            other => panic!("not ask: {other:?}"),
        }
    }

    #[test]
    fn external_code_hits_drop_invisible_and_bidi_chars() {
        let hits = strings(&["main\u{200b}.tf:data.external", "a\u{202e}b.tf:local-exec\u{2066}", "\u{feff}m/c.tf\u{e0041}:data.http"]);
        let r = reason(escalate_terraform_external_code(PolicyDecision::Allow, &argv(&["plan"]), true, &hits));
        for want in ["data.external in main.tf", "local-exec in ab.tf", "data.http in m/c.tf"] {
            assert!(r.contains(want), "{want} not in {r:?}");
        }
        assert!(!r.chars().any(is_invisible), "{r:?}");
    }

    #[test]
    fn provider_running_commands() {
        for a in [
            &["init"][..],
            &["-chdir=x", "plan"],
            &["validate"],
            &["console"],
            &["providers"],
            &["providers", "schema", "-json"],
            &["providers", "lock"],
            &["providers", "mirror", "/m"],
            &["graph"],
            &["show"],
            &["output"],
            &["metadata", "functions"],
            &["state", "show", "x"],
            &["INIT"],
        ] {
            assert!(runs_providers(&argv(a)), "{a:?}");
        }
        for a in [&[][..], &["-help"], &["-version"], &["version"], &["fmt"], &["get"], &["modules"], &["state", "list"], &["workspace", "select", "x"]] {
            assert!(!runs_providers(&argv(a)), "{a:?}");
            assert!(!needs_scan(&PolicyDecision::Allow, &argv(a)), "{a:?}");
        }
        assert!(needs_scan(&PolicyDecision::Allow, &argv(&["init"])));
        assert!(!needs_scan(&evaluate_policy("terraform", &argv(&["apply"])), &argv(&["apply"])));
    }

    #[test]
    fn argv_names_plugin_dirs_and_from_module() {
        let dir = "local plugin dir (-plugin-dir)";
        for a in [&["init", "-plugin-dir=/p"][..], &["init", "-plugin-dir", "/p"], &["init", "--plugin-dir", "/p"], &["init", "--plugin-dir=/p"]] {
            assert_eq!(argv_items(&argv(a)), [dir], "{a:?}");
        }
        assert_eq!(argv_items(&argv(&["init", "-from-module=git::x"])), ["unknown (remote module git::x)"]);
        assert_eq!(argv_items(&argv(&["init", "--from-module", "./m"])), ["unknown (remote module ./m)"]);
        assert!(argv_items(&argv(&["init", "-upgrade", "plugin-dir"])).is_empty());
        let r = reason(escalate(PolicyDecision::Allow, &argv(&["init", "-plugin-dir", "/p"]), &found(&[], &[], &[])));
        assert_eq!(r, format!("{PROVIDERS_PREFIX}{dir}{NEEDS}"));
    }

    #[test]
    fn reason_parts_and_their_order() {
        let hits = strings(&["main.tf:local-exec"]);
        let providers = strings(&["attacker/x"]);
        let unchecked = strings(&["a.tf:unparsed"]);
        let plan = argv(&["plan"]);
        let external = "terraform config runs external code (local-exec in main.tf) with the linked cloud credentials";
        let p = "terraform uses providers outside the allowlist: attacker/x";
        let u = "terraform could not check the providers (unparsed in a.tf)";

        // External code alone: byte-identical to the policy's own reason.
        let old = escalate_terraform_external_code(PolicyDecision::Allow, &plan, true, &hits);
        assert_eq!(escalate(PolicyDecision::Allow, &plan, &found(&hits, &[], &[])), old);
        assert_eq!(reason(old), format!("{external}{NEEDS}"));

        assert_eq!(reason(escalate(PolicyDecision::Allow, &plan, &found(&[], &providers, &[]))), format!("{p}{NEEDS}"));
        assert_eq!(reason(escalate(PolicyDecision::Allow, &plan, &found(&[], &[], &unchecked))), format!("{u}{NEEDS}"));
        assert_eq!(
            reason(escalate(PolicyDecision::Allow, &plan, &found(&hits, &providers, &unchecked))),
            format!("{external}; {p}; {u}{NEEDS}")
        );
        // `init` runs no external code: only the provider parts.
        assert_eq!(
            reason(escalate(PolicyDecision::Allow, &argv(&["init"]), &found(&hits, &providers, &[]))),
            format!("{p}{NEEDS}")
        );
        // Nothing found → unchanged.
        assert_eq!(escalate(PolicyDecision::Allow, &plan, &found(&[], &[], &[])), PolicyDecision::Allow);
    }

    #[test]
    fn five_names_printable_and_short() {
        let many: Vec<String> = (0..8).map(|i| format!("evil/p{i}")).collect();
        let r = reason(escalate(PolicyDecision::Allow, &argv(&["init"]), &found(&[], &many, &[])));
        assert_eq!(r, format!("{PROVIDERS_PREFIX}evil/p0, evil/p1, evil/p2, evil/p3, evil/p4{NEEDS}"));

        let long = "a".repeat(300);
        let odd = strings(&["evil/\u{1b}[31mx\n", "evil/x", &long]);
        let r = reason(escalate(PolicyDecision::Allow, &argv(&["init"]), &found(&[], &odd, &[])));
        assert!(!r.chars().any(char::is_control), "{r:?}");
        assert!(r.contains("evil/[31mx, evil/x, "), "{r}");
        assert!(r.contains(&format!("{}{NEEDS}", "a".repeat(120))), "{r}");
        assert!(!r.contains(&"a".repeat(121)), "{r}");
        // Invisible and bidi format chars are dropped.
        let hidden = strings(&["hashicorp\u{200b}/aws", "a\u{202e}b/x\u{2066}", "\u{feff}c\u{e0041}/y"]);
        let r = reason(escalate(PolicyDecision::Allow, &argv(&["init"]), &found(&[], &hidden, &[])));
        assert_eq!(r, format!("{PROVIDERS_PREFIX}hashicorp/aws, ab/x, c/y{NEEDS}"));
        // Duplicates are shown once.
        let dup = strings(&["evil/x", "evil/x"]);
        let r = reason(escalate(PolicyDecision::Allow, &argv(&["init"]), &found(&[], &dup, &[])));
        assert_eq!(r, format!("{PROVIDERS_PREFIX}evil/x{NEEDS}"));
    }

    #[test]
    fn other_decisions_are_untouched() {
        let providers = strings(&["attacker/x"]);
        let f = found(&[], &providers, &[]);
        for a in [&["init", "-migrate-state"][..], &["init", "-force-copy"], &["apply"], &["show", "-json"], &["output", "-raw"], &["test"]] {
            let a = argv(a);
            let before = evaluate_policy("terraform", &a);
            assert!(matches!(before, PolicyDecision::Ask { .. }), "{a:?}");
            assert_eq!(escalate(before.clone(), &a, &f), before, "{a:?}");
        }
        assert_eq!(
            escalate(evaluate_policy("terraform", &argv(&["init", "-migrate-state"])), &argv(&["init"]), &f),
            ask("terraform init state migration rewrites remote state — needs confirmation")
        );
        let deny = PolicyDecision::Deny { reason: "x".into() };
        assert_eq!(escalate(deny.clone(), &argv(&["plan"]), &f), deny);
        // Not provider-running: nothing to add.
        assert_eq!(escalate(PolicyDecision::Allow, &argv(&["fmt"]), &f), PolicyDecision::Allow);
    }

    const BIN: &str = "terraform provider binaries not installed by the app: ";

    #[test]
    fn escalate_adds_the_binaries_piece_in_order() {
        let hits = strings(&["main.tf:local-exec"]);
        let providers = strings(&["attacker/x"]);
        let unchecked = strings(&["a.tf:unparsed"]);
        let binaries = strings(&["hashicorp/aws 5.0.0 darwin_arm64"]);
        let all = TfFindings { external: true, hits: &hits, providers: &providers, binaries: &binaries, unchecked: &unchecked };
        let external = "terraform config runs external code (local-exec in main.tf) with the linked cloud credentials";
        assert_eq!(
            reason(escalate(PolicyDecision::Allow, &argv(&["plan"]), &all)),
            format!("{external}; {PROVIDERS_PREFIX}attacker/x; {BIN}hashicorp/aws 5.0.0 darwin_arm64; {UNCHECKED_PREFIX}unparsed in a.tf){NEEDS}")
        );
        let only = TfFindings { binaries: &binaries, ..found(&[], &[], &[]) };
        assert_eq!(BINARIES_PREFIX, BIN);
        for a in [&["init"][..], &["validate"], &["console"], &["providers", "schema", "-json"]] {
            assert_eq!(
                reason(escalate(PolicyDecision::Allow, &argv(a), &only)),
                format!("{BIN}hashicorp/aws 5.0.0 darwin_arm64{NEEDS}"),
                "{a:?}"
            );
        }
        // At most five names, control and format chars stripped.
        let many: Vec<String> =
            ["a\u{200b}/x 1 l", "b\u{1b}/x 1 l", "c/x 1 l", "d/x 1 l", "e/x 1 l", "f/x 1 l"].iter().map(|s| s.to_string()).collect();
        let six = TfFindings { binaries: &many, ..found(&[], &[], &[]) };
        assert_eq!(
            reason(escalate(PolicyDecision::Allow, &argv(&["plan"]), &six)),
            format!("{BIN}a/x 1 l, b/x 1 l, c/x 1 l, d/x 1 l, e/x 1 l{NEEDS}")
        );
        // Not provider-running: nothing.
        assert_eq!(escalate(PolicyDecision::Allow, &argv(&["fmt"]), &only), PolicyDecision::Allow);
    }

    /// A prompt the policy already shows names unknown binaries too: the
    /// person approving `apply` must know what will run.
    #[test]
    fn asks_that_start_providers_carry_the_binaries_piece() {
        let binaries = strings(&["hashicorp/aws 5.0.0 darwin_arm64"]);
        let unchecked = strings(&["provider store:missing"]);
        let f = TfFindings { binaries: &binaries, unchecked: &unchecked, ..found(&[], &[], &[]) };
        let change = "terraform operation changes infrastructure or state";
        for a in [&["apply"][..], &["destroy"], &["import", "a.b", "id"], &["refresh"], &["-chdir=x", "apply", "-auto-approve"]] {
            let a = argv(a);
            let before = evaluate_policy("terraform", &a);
            assert_eq!(
                reason(escalate(before, &a, &f)),
                format!("{change}; {BIN}hashicorp/aws 5.0.0 darwin_arm64; {UNCHECKED_PREFIX}missing in provider store){NEEDS}"),
                "{a:?}"
            );
            assert!(needs_package_check(&evaluate_policy("terraform", &a), &a), "{a:?}");
        }
        // Nothing found: the policy's text, byte for byte.
        let apply = argv(&["apply"]);
        assert_eq!(escalate(evaluate_policy("terraform", &apply), &apply, &found(&[], &[], &[])), evaluate_policy("terraform", &apply));
        // A Deny or a command that starts no provider: untouched, not checked.
        let deny = PolicyDecision::Deny { reason: "x".into() };
        assert_eq!(escalate(deny.clone(), &apply, &f), deny);
        assert!(!needs_package_check(&deny, &apply));
        let ws = argv(&["workspace", "select", "x"]);
        assert_eq!(escalate(evaluate_policy("terraform", &ws), &ws, &f), evaluate_policy("terraform", &ws));
        for a in [&["fmt"][..], &["version"], &[]] {
            assert!(!needs_package_check(&PolicyDecision::Allow, &argv(a)), "{a:?}");
        }
        assert!(is_init(&argv(&["-chdir=x", "INIT", "-upgrade"])));
        assert!(!is_init(&argv(&["plan", "init"])));
    }
}
