//! Turns the broker's English `Ask` reason into codes + parameters the UI can
//! translate. The English text stays the source of truth (audit log, the deny
//! answer to the agent); this only reads it back. Its grammar:
//!
//! `<base>[; <az subscription>][ (as <Provider> account <D>[, as Azure account <D>])]`
//!
//! where the az subscription part can also be the whole base, and a terraform
//! base can be several `; `-joined parts (external code, providers outside the
//! allowlist, unknown provider binaries, unchecked providers) before one
//! ` — needs confirmation`, the first of which can be a policy text. A glab
//! base can start with the repo-local config part, then `; ` and the policy's
//! text. Any base can start with the output paths outside the run's folders,
//! alone before ` — needs confirmation` or before `; ` and the rest. Anything
//! not recognised yields no parts, and the UI falls back to the
//! English text.

use crate::runs::broker::exec::cli_config::GLAB_LOCAL_CONFIG;
use crate::runs::broker::exec::out_paths::OUTSIDE_PREFIX;
use crate::runs::broker::policy::api_call::{self, ApiCause};
use crate::runs::broker::policy::terraform_providers::{BINARIES_PREFIX, PROVIDERS_PREFIX, UNCHECKED_PREFIX};
use crate::runs::permission::ReasonPart;

/// Every fixed `ask("…")` text of the policy and its code. A drift test fails
/// when the policy gains a text that is not listed here.
const BASE: &[(&str, &str)] = &[
    ("unknown tool — needs confirmation", "unknownTool"),
    ("empty git command — needs confirmation", "gitEmpty"),
    ("git push writes to remote — needs confirmation", "gitPush"),
    ("unknown or unlisted git subcommand — needs confirmation", "gitUnlisted"),
    ("empty command — needs confirmation", "emptyCommand"),
    ("auth subcommand is sensitive — needs confirmation", "authSensitive"),
    ("write operation — needs confirmation", "writeOperation"),
    ("unknown or unlisted subcommand — needs confirmation", "unlistedSubcommand"),
    ("empty aws command — needs confirmation", "awsEmpty"),
    ("unrecognized aws flag before the operation — needs confirmation", "awsFlagBeforeOperation"),
    ("AWS command reveals a secret or credential — needs confirmation", "awsSecret"),
    ("aws s3 write operation — needs confirmation", "awsS3Write"),
    ("unknown or unlisted aws s3 command — needs confirmation", "awsS3Unlisted"),
    ("AWS write operation — needs confirmation", "awsWrite"),
    ("unknown or unlisted aws command — needs confirmation", "awsUnlisted"),
    ("terraform init state migration rewrites remote state — needs confirmation", "tfInitMigrate"),
    ("terraform output -json/-raw prints sensitive values — needs confirmation", "tfOutputSensitive"),
    ("terraform show -json prints sensitive values — needs confirmation", "tfShowSensitive"),
    ("terraform test may apply real infrastructure — needs confirmation", "tfTest"),
    ("terraform state pull prints the raw state (secrets) — needs confirmation", "tfStatePull"),
    ("terraform state mutation — needs confirmation", "tfStateMutation"),
    ("terraform workspace change — needs confirmation", "tfWorkspace"),
    ("terraform operation changes infrastructure or state — needs confirmation", "tfChange"),
    ("unknown or unlisted terraform command — needs confirmation", "tfUnlisted"),
    ("unrecognized az invocation — needs confirmation", "azUnrecognized"),
    ("az global flags before the command — needs confirmation", "azGlobalFlags"),
    ("`az rest` is an unrestricted backdoor — needs confirmation", "azRest"),
    ("command may reveal a secret (keys/credentials) — needs confirmation", "azSecret"),
    ("Azure write or unlisted az command — needs confirmation", "azWrite"),
];

const PROVIDERS: &[&str] = &["GitHub", "GitLab", "AWS", "Azure"];
const AZ_PREFIX: &str = "az targets subscription \"";
const AZ_MIDDLE: &str = "\", not the default subscription of Azure account ";
const NEEDS: &str = " — needs confirmation";
const TF_PREFIX: &str = "terraform config runs external code";
const TF_SUFFIX: &str = " with the linked cloud credentials — needs confirmation";
const TF_PART_END: &str = " with the linked cloud credentials";

fn part(code: &str, params: &[(&str, &str)]) -> ReasonPart {
    ReasonPart {
        code: code.to_string(),
        params: params.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
    }
}

/// The reason as parts (base, then az subscription, then account(s)); empty
/// when any piece is not recognised. `argv` is the CLI's argv after the tool
/// name, used to name the cause of an `api` call.
pub fn reason_parts(reason: &str, argv: &[String]) -> Vec<ReasonPart> {
    let (rest, accounts) = match split_accounts(reason) {
        Some(v) => v,
        None => return Vec::new(),
    };
    let (base, az) = match rest.find(AZ_PREFIX) {
        Some(0) => ("", Some(rest)),
        Some(i) if rest[..i].ends_with("; ") => (&rest[..i - 2], Some(&rest[i..])),
        _ => (rest, None),
    };
    let mut parts = Vec::new();
    if !base.is_empty() {
        match base_parts(base, argv) {
            Some(p) => parts.extend(p),
            None => return Vec::new(),
        }
    }
    if let Some(az) = az {
        match az_part(az) {
            Some(p) => parts.push(p),
            None => return Vec::new(),
        }
    }
    parts.extend(accounts);
    parts
}

/// Splits a trailing ` (as <Provider> account <D>[, as <Provider> account <D>])`
/// off. `None` when that suffix is there but names an unknown provider.
fn split_accounts(reason: &str) -> Option<(&str, Vec<ReasonPart>)> {
    let Some(start) = reason.strip_suffix(')').and_then(|r| r.rfind(" (as ")) else {
        return Some((reason, Vec::new()));
    };
    let inner = &reason[start + " (as ".len()..reason.len() - 1];
    let mut accounts = Vec::new();
    for one in inner.split(", as ") {
        let (provider, account) = one.split_once(" account ")?;
        if !PROVIDERS.contains(&provider) {
            return None;
        }
        accounts.push(part("asAccount", &[("provider", provider), ("account", account)]));
    }
    Some((&reason[..start], accounts))
}

fn az_part(text: &str) -> Option<ReasonPart> {
    let body = text.strip_prefix(AZ_PREFIX)?.strip_suffix(NEEDS)?;
    let (subscription, account) = body.split_once(AZ_MIDDLE)?;
    let subscription = format!("\"{subscription}\"");
    Some(part("azSubscription", &[("subscription", &subscription), ("account", account)]))
}

fn base_parts(base: &str, argv: &[String]) -> Option<Vec<ReasonPart>> {
    if let Some(rest) = base.strip_prefix(OUTSIDE_PREFIX) {
        if let Some(paths) = rest.strip_suffix(NEEDS).filter(|p| !p.contains("; ")) {
            return Some(vec![part("outsidePath", &[("paths", paths)])]);
        }
        let (paths, rest) = rest.split_once("; ")?;
        let mut parts = vec![part("outsidePath", &[("paths", paths)])];
        parts.extend(base_parts(rest, argv)?);
        return Some(parts);
    }
    if let Some(rest) = base.strip_prefix(GLAB_LOCAL_CONFIG) {
        let local = part("glabLocalConfig", &[]);
        if rest == NEEDS {
            return Some(vec![local]);
        }
        return Some(vec![local, base_part(rest.strip_prefix("; ")?, argv)?]);
    }
    let tf_multi = base.contains("; terraform ")
        || [PROVIDERS_PREFIX, BINARIES_PREFIX, UNCHECKED_PREFIX].iter().any(|p| base.starts_with(p));
    if tf_multi {
        return tf_parts(base);
    }
    base_part(base, argv).map(|p| vec![p])
}

/// Each `; `-joined part of a terraform reason; `None` when one is not known.
/// The first may be the policy's own Ask (`apply` naming unknown binaries).
fn tf_parts(base: &str) -> Option<Vec<ReasonPart>> {
    let body = base.strip_suffix(NEEDS)?;
    body.split("; ")
        .enumerate()
        .map(|(i, piece)| {
            if let Some(names) = piece.strip_prefix(PROVIDERS_PREFIX) {
                return Some(part("tfProviders", &[("providers", names)]));
            }
            if let Some(names) = piece.strip_prefix(BINARIES_PREFIX) {
                return Some(part("tfProviderBinaries", &[("providers", names)]));
            }
            if let Some((_, code)) = BASE.iter().find(|(text, _)| i == 0 && text.strip_suffix(NEEDS) == Some(piece)) {
                return Some(part(code, &[]));
            }
            if let Some(detail) = piece.strip_prefix(UNCHECKED_PREFIX).and_then(|d| d.strip_suffix(')')) {
                return Some(part("tfProvidersUnchecked", &[("detail", detail)]));
            }
            tf_external(piece.strip_prefix(TF_PREFIX)?.strip_suffix(TF_PART_END)?)
        })
        .collect()
}

/// `tfExternalCode` from the text between `TF_PREFIX` and its suffix.
fn tf_external(detail: &str) -> Option<ReasonPart> {
    let detail = match detail.strip_prefix(" (").and_then(|d| d.strip_suffix(')')) {
        Some(d) => d,
        None if detail.is_empty() => "",
        None => return None,
    };
    Some(part("tfExternalCode", &[("detail", detail)]))
}

fn base_part(base: &str, argv: &[String]) -> Option<ReasonPart> {
    if let Some((_, code)) = BASE.iter().find(|(text, _)| *text == base) {
        return Some(part(code, &[]));
    }
    let cause = api_call::first_cause(argv).unwrap_or(ApiCause::NotApi);
    if cause.english() == base {
        let params = cause.params().into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        return Some(ReasonPart { code: cause.code().to_string(), params });
    }
    tf_external(base.strip_prefix(TF_PREFIX)?.strip_suffix(TF_SUFFIX)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(parts: &[&str]) -> Vec<String> {
        parts.iter().map(|s| s.to_string()).collect()
    }

    fn codes(reason: &str, args: &[&str]) -> Vec<String> {
        reason_parts(reason, &argv(args)).into_iter().map(|p| p.code).collect()
    }

    /// Every `ask("…")` literal in the policy source.
    fn policy_literals() -> Vec<String> {
        let src = include_str!("../policy.rs");
        let mut found = Vec::new();
        let mut rest = src;
        while let Some(i) = rest.find("ask(\"") {
            rest = &rest[i + "ask(\"".len()..];
            let end = rest.find("\")").expect("closed literal");
            found.push(rest[..end].to_string());
            rest = &rest[end..];
        }
        found
    }

    #[test]
    fn every_policy_reason_has_a_code() {
        let literals = policy_literals();
        assert!(literals.len() >= 20, "{literals:?}");
        for text in literals {
            assert!(!codes(&text, &[]).is_empty(), "no code for {text:?}");
        }
    }

    #[test]
    fn git_account_suffix() {
        let parts = reason_parts("git push writes to remote — needs confirmation (as GitHub account \"me\" (@u))", &[]);
        assert_eq!(
            parts,
            vec![
                part("gitPush", &[]),
                part("asAccount", &[("provider", "GitHub"), ("account", "\"me\" (@u)")]),
            ]
        );
    }

    #[test]
    fn cloud_account_suffixes() {
        let aws = reason_parts("AWS write operation — needs confirmation (as AWS account \"a\" (123))", &[]);
        assert_eq!(aws[1], part("asAccount", &[("provider", "AWS"), ("account", "\"a\" (123)")]));

        let azure = reason_parts("Azure write or unlisted az command — needs confirmation (as Azure account \"z\" (Sub))", &[]);
        assert_eq!(azure[1], part("asAccount", &[("provider", "Azure"), ("account", "\"z\" (Sub)")]));

        let both = reason_parts(
            "terraform operation changes infrastructure or state — needs confirmation (as AWS account \"a\", as Azure account \"z\")",
            &[],
        );
        assert_eq!(
            both,
            vec![
                part("tfChange", &[]),
                part("asAccount", &[("provider", "AWS"), ("account", "\"a\"")]),
                part("asAccount", &[("provider", "Azure"), ("account", "\"z\"")]),
            ]
        );
    }

    #[test]
    fn az_subscription_joined_or_alone() {
        let az = "az targets subscription \"S\", not the default subscription of Azure account \"L\" — needs confirmation";
        let sub = part("azSubscription", &[("subscription", "\"S\""), ("account", "\"L\"")]);
        let joined = format!("Azure write or unlisted az command — needs confirmation; {az} (as Azure account \"L\")");
        assert_eq!(
            reason_parts(&joined, &[]),
            vec![part("azWrite", &[]), sub.clone(), part("asAccount", &[("provider", "Azure"), ("account", "\"L\"")])]
        );
        assert_eq!(reason_parts(az, &[]), vec![sub]);
    }

    #[test]
    fn terraform_external_code_with_and_without_detail() {
        let with = "terraform config runs external code (local-exec in main.tf, external in data.tf) with the linked cloud credentials — needs confirmation";
        assert_eq!(
            reason_parts(with, &[]),
            vec![part("tfExternalCode", &[("detail", "local-exec in main.tf, external in data.tf")])]
        );
        let without = "terraform config runs external code with the linked cloud credentials — needs confirmation";
        assert_eq!(reason_parts(without, &[]), vec![part("tfExternalCode", &[("detail", "")])]);
    }

    #[test]
    fn terraform_provider_parts() {
        let external = "terraform config runs external code (local-exec in main.tf) with the linked cloud credentials";
        let providers = "terraform uses providers outside the allowlist: attacker/x, local plugin dir (-plugin-dir)";
        let unchecked = "terraform could not check the providers (unparsed in a.tf)";
        let all = format!("{external}; {providers}; {unchecked} — needs confirmation (as AWS account \"a\")");
        assert_eq!(
            reason_parts(&all, &[]),
            vec![
                part("tfExternalCode", &[("detail", "local-exec in main.tf")]),
                part("tfProviders", &[("providers", "attacker/x, local plugin dir (-plugin-dir)")]),
                part("tfProvidersUnchecked", &[("detail", "unparsed in a.tf")]),
                part("asAccount", &[("provider", "AWS"), ("account", "\"a\"")]),
            ]
        );
        assert_eq!(codes(&format!("{providers} — needs confirmation"), &[]), ["tfProviders"]);
        assert_eq!(codes(&format!("{unchecked} — needs confirmation"), &[]), ["tfProvidersUnchecked"]);
        // A piece that is not one of the three: English text only.
        assert!(reason_parts(&format!("{providers}; terraform something else — needs confirmation"), &[]).is_empty());
        assert!(reason_parts(&format!("{external}; {providers}"), &[]).is_empty());
    }

    #[test]
    fn binaries_piece_maps_to_its_code() {
        let bin = "terraform provider binaries not installed by the app: hashicorp/aws 5.0.0 darwin_arm64, hashicorp/null 3.2.0 darwin_arm64";
        let names = [("providers", "hashicorp/aws 5.0.0 darwin_arm64, hashicorp/null 3.2.0 darwin_arm64")];
        assert_eq!(reason_parts(&format!("{bin} — needs confirmation"), &[]), vec![part("tfProviderBinaries", &names)]);
        let unchecked = "terraform could not check the providers (unreadable in hashicorp/x 1.0.0 linux_amd64)";
        assert_eq!(
            codes(&format!("terraform uses providers outside the allowlist: attacker/x; {bin}; {unchecked} — needs confirmation"), &[]),
            ["tfProviders", "tfProviderBinaries", "tfProvidersUnchecked"]
        );
        // After a policy Ask (first piece only), with the account suffix.
        let apply = format!("terraform operation changes infrastructure or state; {bin} — needs confirmation (as AWS account \"a\")");
        assert_eq!(codes(&apply, &[]), ["tfChange", "tfProviderBinaries", "asAccount"]);
        let migrate = format!("terraform init state migration rewrites remote state; {bin}; {unchecked} — needs confirmation");
        assert_eq!(codes(&migrate, &[]), ["tfInitMigrate", "tfProviderBinaries", "tfProvidersUnchecked"]);
        // A policy text after the first piece is not one.
        assert!(reason_parts(&format!("{bin}; terraform workspace change — needs confirmation"), &[]).is_empty());
    }

    #[test]
    fn glab_local_config_alone_or_before_the_policy_text() {
        let alone = format!("{GLAB_LOCAL_CONFIG} — needs confirmation (as GitLab account \"c\")");
        let account = part("asAccount", &[("provider", "GitLab"), ("account", "\"c\"")]);
        assert_eq!(reason_parts(&alone, &[]), vec![part("glabLocalConfig", &[]), account.clone()]);
        let joined = format!("{GLAB_LOCAL_CONFIG}; write operation — needs confirmation (as GitLab account \"c\")");
        assert_eq!(reason_parts(&joined, &[]), vec![part("glabLocalConfig", &[]), part("writeOperation", &[]), account]);
        assert!(reason_parts(&format!("{GLAB_LOCAL_CONFIG}; something else"), &[]).is_empty());
        assert!(reason_parts(GLAB_LOCAL_CONFIG, &[]).is_empty());
    }

    #[test]
    fn outside_path_alone_or_before_the_rest() {
        let outside = || part("outsidePath", &[("paths", "/tmp/x, /etc/y")]);
        let alone = format!("{OUTSIDE_PREFIX}/tmp/x, /etc/y — needs confirmation");
        assert_eq!(reason_parts(&alone, &[]), vec![outside()]);
        let policy = format!("{OUTSIDE_PREFIX}/tmp/x, /etc/y; aws s3 write operation — needs confirmation (as AWS account \"a\")");
        let account = part("asAccount", &[("provider", "AWS"), ("account", "\"a\"")]);
        assert_eq!(reason_parts(&policy, &[]), vec![outside(), part("awsS3Write", &[]), account]);
        let glab = format!("{OUTSIDE_PREFIX}/tmp/x, /etc/y; {GLAB_LOCAL_CONFIG}; write operation — needs confirmation");
        assert_eq!(reason_parts(&glab, &[]), vec![outside(), part("glabLocalConfig", &[]), part("writeOperation", &[])]);
        assert!(reason_parts(&format!("{OUTSIDE_PREFIX}/tmp/x; something else"), &[]).is_empty());
        assert!(reason_parts(&format!("{OUTSIDE_PREFIX}/tmp/x"), &[]).is_empty());
    }

    #[test]
    fn api_cause_comes_from_the_argv() {
        let args = [
            "api",
            "graphql",
            "-f",
            "query=query{repository(owner:\"o\",name:\"r\"){issue(number:1078){title}}}",
            "--jq",
            ".data",
            "-c",
        ];
        let reason = format!("{} (as GitHub account \"me\")", api_call::ask_reason(&argv(&args)));
        assert_eq!(
            reason_parts(&reason, &argv(&args)),
            vec![
                part("apiUnknownFlag", &[("flag", "-c")]),
                part("asAccount", &[("provider", "GitHub"), ("account", "\"me\"")]),
            ]
        );
        let backdoor = "api/graphql is an unrestricted backdoor — needs confirmation";
        assert_eq!(codes(backdoor, &["graphql", "-f", "query=x"]), ["apiBackdoor"]);
    }

    #[test]
    fn unknown_text_has_no_parts() {
        assert!(reason_parts("something new — needs confirmation", &[]).is_empty());
        assert!(reason_parts("write operation — needs confirmation (as Bitbucket account \"x\")", &[]).is_empty());
    }
}
