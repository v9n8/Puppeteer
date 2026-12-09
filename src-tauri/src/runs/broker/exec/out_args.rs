//! Pure: the arguments of an exec command that name a local file or folder
//! the tool writes (`out_paths` checks where they land). Parsing
//! over-approximates on purpose — a token taken for a path that is not one
//! resolves under the cwd and costs nothing while the cwd is the run's, a
//! missed path would let a write out unchecked.

use crate::runs::broker::policy::{aws_command_path, aws_global_flag, AWS_GLOBAL_VALUE_FLAGS};

/// One path a command may write: `raw` as given, resolved against `base`
/// (itself relative to the request cwd; `None` = the cwd).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OutArg {
    pub base: Option<String>,
    pub raw: String,
}

/// aws operations whose output is a blob the CLI writes to its `outfile`
/// positional: every operation of aws-cli 2.39.2 whose output shape has a
/// `payload` member of shape type `blob` (`awscli/botocore/data/<model>/
/// <version>/service-2.json`; the CLI adds `outfile` for exactly these). The
/// `s3` model is the CLI's `s3api`. Listed whether the policy allows them or
/// not, so allowing one later cannot skip this check.
pub(super) const AWS_OUTFILE_OPS: &[(&str, &str)] = &[
    ("agenttoolkit", "get-skill-file"),
    ("apigateway", "get-export"),
    ("apigateway", "get-sdk"),
    ("apigatewayv2", "export-api"),
    ("appconfig", "create-hosted-configuration-version"),
    ("appconfig", "get-configuration"),
    ("appconfig", "get-hosted-configuration-version"),
    ("appconfigdata", "get-latest-configuration"),
    ("appsync", "get-introspection-schema"),
    ("bedrock-agentcore", "invoke-agent-runtime"),
    ("bedrock-runtime", "invoke-model"),
    ("cloudfront", "get-connection-function"),
    ("cloudfront", "get-function"),
    ("codeartifact", "get-package-version-asset"),
    ("codeguruprofiler", "get-profile"),
    ("datazone", "get-lineage-event"),
    ("ebs", "get-snapshot-block"),
    ("geo-maps", "get-glyphs"),
    ("geo-maps", "get-sprites"),
    ("geo-maps", "get-static-map"),
    ("geo-maps", "get-style-descriptor"),
    ("geo-maps", "get-tile"),
    ("glacier", "get-job-output"),
    ("iot-data", "delete-thing-shadow"),
    ("iot-data", "get-thing-shadow"),
    ("iot-data", "update-thing-shadow"),
    ("iotwireless", "get-position-estimate"),
    ("iotwireless", "get-resource-position"),
    ("kinesis-video-archived-media", "get-clip"),
    ("kinesis-video-archived-media", "get-media-for-fragment-list"),
    ("kinesis-video-media", "get-media"),
    ("lakeformation", "get-work-unit-results"),
    ("lambda", "invoke"),
    ("lex-runtime", "post-content"),
    ("lex-runtime", "put-session"),
    ("lexv2-runtime", "put-session"),
    ("lexv2-runtime", "recognize-utterance"),
    ("location", "get-map-glyphs"),
    ("location", "get-map-sprites"),
    ("location", "get-map-style-descriptor"),
    ("location", "get-map-tile"),
    ("medialive", "describe-input-device-thumbnail"),
    ("mediastore-data", "get-object"),
    ("medical-imaging", "get-image-frame"),
    ("medical-imaging", "get-image-set-metadata"),
    ("neptune-graph", "execute-query"),
    ("neptunedata", "execute-gremlin-explain-query"),
    ("neptunedata", "execute-gremlin-profile-query"),
    ("neptunedata", "execute-open-cypher-explain-query"),
    ("omics", "get-read-set"),
    ("omics", "get-reference"),
    ("polly", "synthesize-speech"),
    ("s3api", "get-object"),
    ("s3api", "get-object-annotation"),
    ("s3api", "get-object-torrent"),
    ("sagemaker-geospatial", "get-tile"),
    ("sagemaker-runtime", "invoke-endpoint"),
    ("sagemakerjobruntime", "sample"),
    ("sagemakerjobruntime", "sample-with-response-stream"),
    ("sagemakertrainingsessionruntime", "sample-training-session"),
    ("sagemakertrainingsessionruntime", "sample-training-session-with-response-stream"),
    ("schemas", "get-code-binding-source"),
    ("workmailmessageflow", "get-raw-message-content"),
];

/// terraform `plan` flags that name a file it writes (or a state it may).
const TF_PLAN_PATH_FLAGS: &[&str] = &["out", "generate-config-out", "state", "state-out", "backup"];

/// The paths `tool argv` may write. `Err(label)`: where it writes cannot be
/// told (terraform `-chdir` given twice), so it counts as outside.
pub(super) fn out_args(tool: &str, argv: &[String]) -> Result<Vec<OutArg>, String> {
    match tool {
        "aws" => Ok(aws(argv)),
        "terraform" => terraform(argv),
        "gh" | "glab" => Ok(gh_like(argv)),
        _ => Ok(Vec::new()),
    }
}

fn at_cwd(raw: &str) -> OutArg {
    OutArg { base: None, raw: raw.to_string() }
}

/// A listed operation (or `s3 cp/sync/mv`): every bare token after the
/// operation, except values of aws global flags (`--output json`) and
/// `s3://` URIs. Bucket names and keys are taken too: they resolve under the
/// cwd.
fn aws(argv: &[String]) -> Vec<OutArg> {
    let (path, _) = aws_command_path(argv);
    let [service, op] = path.as_slice() else { return Vec::new() };
    let (service, op) = (service.as_str(), op.as_str());
    let listed = AWS_OUTFILE_OPS.contains(&(service, op)) || (service == "s3" && matches!(op, "cp" | "sync" | "mv"));
    if !listed {
        return Vec::new();
    }
    // Past the operation word (its first match; global flags before it are
    // skipped the way `aws_command_path` does).
    let Some(start) = argv.iter().position(|a| a.eq_ignore_ascii_case(op)) else { return Vec::new() };
    let mut out = Vec::new();
    let mut i = start + 1;
    let mut positional_only = false;
    while i < argv.len() {
        let a = &argv[i];
        i += 1;
        if !positional_only && a == "--" {
            positional_only = true;
            continue;
        }
        if !positional_only && flag_shaped(a) {
            if aws_global_flag(a).is_some_and(|f| AWS_GLOBAL_VALUE_FLAGS.contains(&f)) && !a.contains('=') {
                i += 1;
            }
            continue;
        }
        if !a.to_ascii_lowercase().starts_with("s3://") {
            out.push(at_cwd(a));
        }
    }
    out
}

/// The only `-` tokens taken for a flag, judged on the whole token: `-x`
/// (one letter), `--name`, `--name=value` with a value free of whitespace,
/// `/`, `\\` and `..`. Anything else that starts with `-` may be a path:
/// argparse (aws) reads `-`, `-1`, `"-x y/out"`, `"--zz=a b/out"` as a
/// positional, and a looser shape here once let such a token skip the check.
fn flag_shaped(a: &str) -> bool {
    if let Some(long) = a.strip_prefix("--") {
        let (name, value) = long.split_once('=').map_or((long, None), |(n, v)| (n, Some(v)));
        let name_ok =
            name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
        let value_ok = value.is_none_or(|v| !v.contains(|c: char| c.is_whitespace() || c == '/' || c == '\\') && !v.contains(".."));
        return name_ok && value_ok;
    }
    let mut short = a.chars();
    short.next() == Some('-') && short.next().is_some_and(|c| c.is_ascii_alphabetic()) && short.next().is_none()
}

/// Tokens that are not flags. Go's `flag` (terraform) stops at `--` or at the
/// first non-flag, so every token after either is one.
fn positionals(args: &[String]) -> Vec<String> {
    match args.iter().position(|a| a == "--" || !flag_shaped(a)) {
        Some(p) if args[p] == "--" => args[p + 1..].to_vec(),
        Some(p) => args[p..].to_vec(),
        None => Vec::new(),
    }
}

fn terraform(argv: &[String]) -> Result<Vec<OutArg>, String> {
    let mut chdir: Option<String> = None;
    let mut i = 0;
    while i < argv.len() && argv[i].starts_with('-') {
        let a = &argv[i];
        if let Some(d) = a.strip_prefix("-chdir=").or_else(|| a.strip_prefix("--chdir=")) {
            if chdir.replace(d.to_string()).is_some() {
                return Err("-chdir given twice".into());
            }
        }
        i += 1;
    }
    let Some(command) = argv.get(i).map(|c| c.to_ascii_lowercase()) else { return Ok(Vec::new()) };
    let rest = &argv[i + 1..];
    // The first word: a `-` token never names the subcommand, so taking the
    // first word over-reads `providers mirror` rather than missing it.
    let sub = rest.iter().find(|a| !a.starts_with('-')).map(|s| s.to_ascii_lowercase());
    let under_workdir = |raw: String| OutArg { base: chdir.clone(), raw };
    let workdir = || vec![at_cwd(chdir.as_deref().unwrap_or("."))];
    Ok(match (command.as_str(), sub.as_deref()) {
        ("plan", _) => tf_flag_values(rest).into_iter().map(under_workdir).collect(),
        ("providers", Some("mirror")) => {
            let after = rest.iter().position(|a| a.eq_ignore_ascii_case("mirror")).map_or(rest, |p| &rest[p + 1..]);
            positionals(after).into_iter().map(under_workdir).collect()
        }
        // `-` is stdin / stdout here, not a file.
        ("fmt", _) => {
            let targets: Vec<OutArg> = positionals(rest).into_iter().filter(|a| a != "-").map(under_workdir).collect();
            if targets.is_empty() && !rest.iter().any(|a| a == "-") {
                workdir()
            } else {
                targets
            }
        }
        // They write `.terraform/`, the lock file or the workspace name into
        // the working dir.
        ("init" | "get", _) | ("providers", Some("lock")) | ("workspace", Some("select")) => workdir(),
        _ => Vec::new(),
    })
}

/// Values of [`TF_PLAN_PATH_FLAGS`]: `-x=v`, `--x=v`, `-x v`, `--x v`.
fn tf_flag_values(args: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (j, a) in args.iter().enumerate() {
        let Some(flag) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')) else { continue };
        let (name, value) = match flag.split_once('=') {
            Some((n, v)) => (n, Some(v.to_string())),
            None => (flag, args.get(j + 1).cloned()),
        };
        if TF_PLAN_PATH_FLAGS.contains(&name) {
            out.extend(value);
        }
    }
    out
}

/// Values of `-o`, `-O`, `-D`, `--output`, `--dir` in any form (`-o v`,
/// `-ov`, `-o=v`, `--output v`, `--output=v`; in a short cluster like `-wo v`
/// the first `o`/`O`/`D` takes the rest or the next token). A value that is
/// a format (`--output json`) resolves under the cwd.
fn gh_like(argv: &[String]) -> Vec<OutArg> {
    let mut out = Vec::new();
    for (i, a) in argv.iter().enumerate() {
        let next = || argv.get(i + 1).cloned();
        let value = if let Some(long) = a.strip_prefix("--") {
            match long.split_once('=') {
                Some(("output" | "dir", v)) => Some(v.to_string()),
                None if matches!(long, "output" | "dir") => next(),
                _ => None,
            }
        } else if let Some(cluster) = a.strip_prefix('-') {
            cluster.find(['o', 'O', 'D']).and_then(|p| {
                let tail = &cluster[p + 1..];
                let tail = tail.strip_prefix('=').unwrap_or(tail);
                if tail.is_empty() {
                    next()
                } else {
                    Some(tail.to_string())
                }
            })
        } else {
            None
        };
        out.extend(value.map(|v| at_cwd(&v)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    fn raws(tool: &str, a: &[&str]) -> Vec<String> {
        out_args(tool, &args(a)).unwrap().into_iter().map(|o| o.raw).collect()
    }

    #[test]
    fn aws_takes_bare_tokens_after_a_listed_operation() {
        let a = ["--region", "eu-west-1", "s3api", "get-object", "--bucket", "b", "--key", "k", "--output", "json", "out.bin"];
        assert_eq!(raws("aws", &a), ["b", "k", "out.bin"]);
        // Global value flags anywhere (also abbreviated), `=` forms and s3 URIs are not paths.
        let a = ["lambda", "invoke", "--function-name=f", "--reg", "x", "--query=y", "/tmp/r.json"];
        assert_eq!(raws("aws", &a), ["/tmp/r.json"]);
        assert_eq!(raws("aws", &["s3", "cp", "s3://b/k", "./local", "--acl", "private"]), ["./local", "private"]);
        assert_eq!(raws("aws", &["s3", "sync", "S3://b/p", "/tmp/d"]), ["/tmp/d"]);
        assert!(raws("aws", &["ec2", "describe-instances", "/tmp/x"]).is_empty());
        assert!(raws("aws", &["s3", "ls", "/tmp/x"]).is_empty());
        assert!(raws("aws", &["s3api"]).is_empty());
    }

    #[test]
    fn aws_takes_dash_tokens_argparse_reads_as_the_outfile() {
        let get = |tail: &[&str]| {
            let a: Vec<&str> = ["s3api", "get-object", "--bucket", "b", "--key", "k"].iter().chain(tail).copied().collect();
            raws("aws", &a)
        };
        assert_eq!(get(&["-x y/out"]), ["b", "k", "-x y/out"]);
        assert_eq!(get(&["--", "-zz"]), ["b", "k", "-zz"]);
        assert_eq!(get(&["-"]), ["b", "k", "-"]);
        assert_eq!(get(&["-1"]), ["b", "k", "-1"]);
        assert_eq!(get(&["-.5"]), ["b", "k", "-.5"]);
        assert_eq!(get(&["--", "-x/../../.zshrc"]), ["b", "k", "-x/../../.zshrc"]);
        // After `--` a global flag is a path too, and takes no value.
        assert_eq!(get(&["--", "--region", "x"]), ["b", "k", "--region", "x"]);
        // Flags, abbreviated or with `=`, stay flags before `--`.
        assert_eq!(get(&["--no-sign-request", "--reg=x", "--region=us-east-1", "-x", "o"]), ["b", "k", "o"]);
        // The whole token is judged: a value with whitespace, `/`, `\` or `..`,
        // or a short flag longer than one letter, may be the outfile.
        for t in ["--zz=a b/out", "-z=a b/out", "--zz=../x", "--x=a/b", "--x=a\\b", "--zz=a b/../../.zshrc", "-zz", "--=x"] {
            assert_eq!(get(&[t]), ["b", "k", t], "{t}");
        }
    }

    #[test]
    fn every_listed_aws_operation_is_well_formed() {
        for (svc, op) in AWS_OUTFILE_OPS {
            assert_eq!(raws("aws", &[svc, op, "/tmp/o"]), ["/tmp/o"], "{svc} {op}");
        }
        assert_eq!(AWS_OUTFILE_OPS.len(), 63);
    }

    #[test]
    fn terraform_plan_path_flags_in_every_form() {
        for a in [&["plan", "-out=p"][..], &["plan", "-out", "p"], &["plan", "--out=p"], &["plan", "--out", "p"]] {
            assert_eq!(raws("terraform", a), ["p"], "{a:?}");
        }
        let a = ["plan", "-generate-config-out=g.tf", "-state=s", "-state-out", "so", "-backup=b", "-var", "x=1"];
        assert_eq!(raws("terraform", &a), ["g.tf", "s", "so", "b"]);
        assert!(raws("terraform", &["plan", "-output=x"]).is_empty());
        let chdir = out_args("terraform", &args(&["-chdir=sub", "plan", "-out=p"])).unwrap();
        assert_eq!(chdir, [OutArg { base: Some("sub".into()), raw: "p".into() }]);
    }

    #[test]
    fn terraform_commands_that_write_the_working_dir() {
        for c in [&["init"][..], &["get"], &["providers", "lock"], &["workspace", "select", "dev"], &["fmt"]] {
            assert_eq!(raws("terraform", c), ["."], "{c:?}");
        }
        assert_eq!(raws("terraform", &["-chdir=env", "init", "-plugin-dir", "/p"]), ["env"]);
        // A single-dash long flag is not flag-shaped: taken as a path, it
        // resolves under the working dir.
        assert_eq!(raws("terraform", &["providers", "mirror", "-platform=linux_amd64", "/tmp/m"]), ["-platform=linux_amd64", "/tmp/m"]);
        assert_eq!(raws("terraform", &["providers", "-no-color", "mirror", "/tmp/m"]), ["/tmp/m"]);
        assert_eq!(raws("terraform", &["fmt", "-x", "a", "b"]), ["a", "b"]);
        // Go's `flag` stops at the first non-flag: what follows is an argument.
        assert_eq!(raws("terraform", &["fmt", ".", "-zz"]), [".", "-zz"]);
        assert_eq!(raws("terraform", &["fmt", "a", "-x"]), ["a", "-x"]);
        assert!(raws("terraform", &["fmt", "-"]).is_empty());
        // Go's `flag` reads every token after `--` as an argument.
        assert_eq!(raws("terraform", &["providers", "mirror", "--", "-d/../../x"]), ["-d/../../x"]);
        assert_eq!(raws("terraform", &["fmt", "-x", "--", "-d/../x.tf"]), ["-d/../x.tf"]);
        for c in [&["validate"][..], &["show"], &["providers"], &["providers", "schema", "-json"], &["workspace", "list"], &[]] {
            assert!(raws("terraform", c).is_empty(), "{c:?}");
        }
        assert_eq!(out_args("terraform", &args(&["-chdir=a", "-chdir=b", "plan"])), Err("-chdir given twice".into()));
    }

    #[test]
    fn gh_output_flags_in_every_form() {
        let forms: [&[&str]; 9] = [
            &["-o", "P"],
            &["-oP"],
            &["-o=P"],
            &["--output", "P"],
            &["--output=P"],
            &["-O", "P"],
            &["-D", "P"],
            &["--dir", "P"],
            &["-wo", "P"],
        ];
        for f in forms {
            let a: Vec<&str> = ["release", "download"].into_iter().chain(f.iter().copied()).collect();
            assert!(raws("gh", &a).contains(&"P".to_string()), "{f:?}");
            assert!(raws("glab", &a).contains(&"P".to_string()), "{f:?}");
        }
        assert!(raws("gh", &["pr", "list", "--limit", "5", "-w", "--json", "title"]).is_empty());
        assert!(raws("gh", &["pr", "list", "--outputs", "x"]).is_empty());
        assert!(raws("az", &["-o", "/tmp/x"]).is_empty());
    }
}
