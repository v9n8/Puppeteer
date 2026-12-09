//! `aws` runs as the project's linked account: an argv that picks a profile
//! (`--profile` or any abbreviation of it, in any case) is refused before
//! policy, so no permission rule or approval can let it through. The shim
//! strips an exact `--profile <name>` and sends it as `aws_profile`, so
//! only a raw request or an abbreviation gets here.

/// The deny reason.
const PROFILE_FIXED: &str = "aws: the AWS account is the project's linked account; remove --profile from the \
     command (to use another linked account, set PUPPETEER_AWS_ACCOUNT)";

/// `token` selects a profile: its name (before `=`) is `--profile` or a
/// prefix of it longer than `--`, in any ASCII case. No other aws flag is
/// such a prefix, and the CLI never takes a separate `--p…` token as a value.
fn is_profile_flag(token: &str) -> bool {
    let name = token.split('=').next().unwrap_or(token).to_ascii_lowercase();
    name.len() > 2 && "--profile".starts_with(&name)
}

/// `Err` = deny reason, when an `aws` argv picks a profile anywhere.
pub(super) fn refuse(tool: &str, argv: &[String]) -> Result<(), String> {
    if tool == "aws" && argv.iter().any(|a| is_profile_flag(a)) {
        return Err(PROFILE_FIXED.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(tool: &str, argv: &str) -> Result<(), String> {
        let argv: Vec<String> = if argv.is_empty() { Vec::new() } else { argv.split(' ').map(str::to_string).collect() };
        refuse(tool, &argv)
    }

    #[test]
    fn every_spelling_and_position_of_a_profile_is_denied() {
        for argv in [
            "--profile x s3 ls",
            "--profile=x s3 ls",
            "--prof x s3 ls",
            "--pro x s3 ls",
            "--pr x s3 ls",
            "--p x s3 ls",
            "--prof=x s3 ls",
            "--PROFILE x s3 ls",
            "--Prof x s3 ls",
            "--PROF=x s3 ls",
            "ec2 --prof x describe-instances",
            "s3 ls --profile x",
            "s3 ls --profile",
            "s3 ls -- --profile x",
            "logs filter-log-events --filter-pattern --profile",
            "configure --profile x",
        ] {
            let reason = check("aws", argv).expect_err(argv);
            assert!(reason.contains("remove --profile"), "{argv}: {reason}");
        }
    }

    #[test]
    fn values_other_flags_and_other_tools_are_unchanged() {
        for argv in [
            "s3 ls",
            "sts get-caller-identity --query=--profile",
            "logs filter-log-events --filter-pattern=--prof",
            "s3 cp f s3://b/--pro",
            "s3api list-objects --prefix p",
            "s3api list-objects --page-size 5",
            "dynamodb scan --projection-expression x",
            "s3 ls --profiles",
            "s3 ls --",
            "s3 ls --=x",
            "s3 ls -p",
            "",
        ] {
            assert_eq!(check("aws", argv), Ok(()), "{argv}");
        }
        // One token holding a space: not a flag name (the CLI rejects it as unknown).
        assert_eq!(refuse("aws", &["--profile x".to_string()]), Ok(()));
        for tool in ["terraform", "gh", "az"] {
            assert_eq!(check(tool, "--profile x"), Ok(()), "{tool}");
        }
    }
}
