//! AWS reads that print a secret value or a usable credential. `evaluate_aws`
//! asks before them, ahead of its `describe-/list-/get-/lookup-` allow, so a
//! read that looks harmless by its prefix still reaches the run's approver.
//! Pure, like the rest of the policy; the `ask(…)` text stays in `policy.rs`,
//! where `approver/reason.rs` scans for it.

use super::aws_flag_is;

/// What makes a listed operation print its secret.
enum When {
    Always,
    /// Any of these flags (CLI abbreviations count).
    AnyFlag(&'static [&'static str]),
    /// Unless this exact flag is present (an abbreviation is not trusted) and
    /// its `--no-` form is not.
    UnlessFlag(&'static str),
    /// A token, or the value after `=`, equal to this ignoring case.
    Value(&'static str),
}

use When::*;

/// `(service, operations, when, why)`: why names the output field that holds
/// the secret. Every condition also holds with `--cli-input-json` /
/// `--cli-input-yaml`, which can set any parameter without its flag.
const SECRET_READS: &[(&str, &[&str], When, &str)] = &[
    ("secretsmanager", &["get-secret-value"], Always, "SecretString / SecretBinary"),
    (
        "ssm",
        &["get-parameter", "get-parameters", "get-parameters-by-path", "get-parameter-history"],
        AnyFlag(&["--with-decryption"]),
        "decrypted SecureString values",
    ),
    // `--include-value` (of `get-api-key`) is a prefix of `--include-values`.
    ("apigateway", &["get-api-key", "get-api-keys"], AnyFlag(&["--include-values"]), "the key values"),
    (
        "glue",
        &["get-connection", "get-connections"],
        UnlessFlag("--hide-password"),
        "ConnectionProperties.PASSWORD",
    ),
    ("ec2", &["describe-instance-attribute"], Value("userData"), "UserData.Value"),
    // `--priv-launch-key` decrypts it.
    ("ec2", &["get-password-data"], Always, "the Windows admin password"),
    (
        "ec2",
        &[
            "get-launch-template-data",
            "describe-launch-template-versions",
            "describe-spot-fleet-requests",
            "describe-spot-instance-requests",
        ],
        Always,
        "LaunchTemplateData.UserData, LaunchSpecification(s).UserData",
    ),
    ("autoscaling", &["describe-launch-configurations"], Always, "LaunchConfigurations[].UserData"),
    // `get-login` (CLI v1) prints `docker login -u AWS -p <password>`.
    (
        "ecr",
        &["get-login-password", "get-authorization-token", "get-login"],
        Always,
        "the registry password",
    ),
    ("ecr-public", &["get-login-password", "get-authorization-token"], Always, "the registry password"),
    ("eks", &["get-token"], Always, "a cluster bearer token"),
    ("codeartifact", &["get-authorization-token"], Always, "a repository token"),
    ("kms", &["decrypt"], Always, "the plaintext"),
    (
        "redshift",
        &["get-cluster-credentials", "get-cluster-credentials-with-iam"],
        Always,
        "DbUser / DbPassword",
    ),
    ("redshift-serverless", &["get-credentials"], Always, "dbUser / dbPassword"),
    (
        "lightsail",
        &["get-instance-access-details", "get-relational-database-master-user-password"],
        Always,
        "SSH keys / masterUserPassword",
    ),
    // `list-functions` returns the same variables for every function,
    // `list-versions-by-function` for every version.
    (
        "lambda",
        &["get-function", "get-function-configuration", "list-functions", "list-versions-by-function"],
        Always,
        "Environment.Variables",
    ),
    ("ecs", &["describe-task-definition"], Always, "containerDefinitions[].environment"),
    ("batch", &["describe-job-definitions"], Always, "the container / node / ecs environment"),
    ("cognito-idp", &["describe-user-pool-client"], Always, "UserPoolClient.ClientSecret"),
    ("cognito-idp", &["describe-identity-provider"], Always, "ProviderDetails.client_secret"),
    // `ApiKey` has no other field the key could be in: `id` is what clients send.
    ("appsync", &["list-api-keys"], Always, "apiKeys[].id"),
    ("ivs", &["get-stream-key"], Always, "streamKey.value"),
    (
        "amplify",
        &["get-app", "get-branch", "list-apps", "list-branches"],
        Always,
        "basicAuthCredentials, environmentVariables",
    ),
    ("apprunner", &["describe-service"], Always, "RuntimeEnvironmentVariables"),
    // Environment properties are option settings of namespace
    // `aws:elasticbeanstalk:application:environment`.
    ("elasticbeanstalk", &["describe-configuration-settings"], Always, "OptionSettings[].Value"),
];

/// `service` / `op` come lower-cased from `aws_command_path`; `argv` is raw.
pub(super) fn reveals_secret(service: &str, op: &str, argv: &[String]) -> bool {
    SECRET_READS
        .iter()
        .any(|(s, ops, when, _)| *s == service && ops.contains(&op) && holds(when, argv))
}

fn holds(when: &When, argv: &[String]) -> bool {
    let cli_input = argv
        .iter()
        .any(|a| aws_flag_is(a, "--cli-input-json") || aws_flag_is(a, "--cli-input-yaml"));
    cli_input
        || match when {
            Always => true,
            AnyFlag(flags) => argv.iter().any(|a| flags.iter().any(|f| aws_flag_is(a, f))),
            UnlessFlag(flag) => {
                let negated = format!("--no-{}", &flag[2..]);
                !argv.iter().any(|a| a == flag) || argv.iter().any(|a| aws_flag_is(a, &negated))
            }
            Value(v) => argv.iter().any(|a| {
                a.eq_ignore_ascii_case(v) || a.split_once('=').is_some_and(|(_, val)| val.eq_ignore_ascii_case(v))
            }),
        }
}

#[cfg(test)]
mod tests {
    use super::super::{evaluate_policy, PolicyDecision};
    use super::*;

    const SECRET: &str = "AWS command reveals a secret or credential — needs confirmation";

    fn aws(parts: &[&str]) -> PolicyDecision {
        let argv: Vec<String> = parts.iter().map(|s| s.to_string()).collect();
        evaluate_policy("aws", &argv)
    }

    fn secret_ask() -> PolicyDecision {
        PolicyDecision::Ask { reason: SECRET.to_string() }
    }

    #[test]
    fn added_secret_reads_ask() {
        for a in [
            &["glue", "get-connection", "--name", "c"][..],
            &["glue", "get-connections"],
            &["cognito-idp", "describe-user-pool-client", "--user-pool-id", "p", "--client-id", "c"],
            &["ecs", "describe-task-definition", "--task-definition", "t"],
            &["batch", "describe-job-definitions"],
            &["appsync", "list-api-keys", "--api-id", "a"],
            &["ec2", "describe-instance-attribute", "--instance-id", "i", "--attribute", "userData"],
            &["ec2", "describe-instance-attribute", "--instance-id", "i", "--attribute=userData"],
            &["ec2", "describe-instance-attribute", "--instance-id", "i", "--attr", "userData"],
            &["lightsail", "get-relational-database-master-user-password", "--relational-database-name", "d"],
            &["ivs", "get-stream-key", "--arn", "a"],
            &["ecr", "get-login", "--no-include-email"],
            &["ec2", "get-launch-template-data", "--instance-id", "i"],
            &["ec2", "describe-launch-template-versions", "--launch-template-id", "l"],
            &["ec2", "--region", "x", "describe-launch-template-versions"],
            &["ec2", "describe-spot-fleet-requests"],
            &["ec2", "describe-spot-instance-requests", "--spot-instance-request-ids", "sir-1"],
            &["autoscaling", "describe-launch-configurations"],
            &["cognito-idp", "describe-identity-provider", "--user-pool-id", "p", "--provider-name", "g"],
            &["amplify", "get-app", "--app-id", "a"],
            &["amplify", "get-branch", "--app-id", "a", "--branch-name", "b"],
            &["amplify", "list-apps"],
            &["amplify", "list-branches", "--app-id", "a"],
            &["apprunner", "describe-service", "--service-arn", "a"],
            &["elasticbeanstalk", "describe-configuration-settings", "--application-name", "a"],
            &["lambda", "list-functions"],
            &["lambda", "list-versions-by-function", "--function-name", "f"],
            &["--region", "eu-west-1", "glue", "get-connection", "--name", "c"],
            &["--output=json", "lambda", "list-functions"],
        ] {
            assert_eq!(aws(a), secret_ask(), "argv={a:?}");
        }
    }

    #[test]
    fn conditional_rows() {
        for a in [
            &["glue", "get-connection", "--name", "c", "--hide-password"][..],
            &["glue", "get-connections", "--hide-password"],
            &["ec2", "describe-instance-attribute", "--instance-id", "i", "--attribute", "instanceType"],
        ] {
            assert_eq!(aws(a), PolicyDecision::Allow, "argv={a:?}");
        }
        for a in [
            &["glue", "get-connection", "--name", "c", "--hide-pass"][..],
            &["glue", "get-connection", "--name", "c", "--hide-password", "--no-hide-password"],
            &["glue", "get-connections", "--hide-password", "--cli-input-json", "file://x"],
            &["ec2", "describe-instance-attribute", "--instance-id", "i", "--attribute", "USERDATA"],
            &["ec2", "describe-instance-attribute", "--cli-input-yaml", "file://x"],
        ] {
            assert_eq!(aws(a), secret_ask(), "argv={a:?}");
        }
    }

    #[test]
    fn controls_stay_allowed() {
        for a in [
            &["iam", "get-user-policy", "--user-name", "u", "--policy-name", "p"][..],
            &["cognito-idp", "list-user-pool-clients", "--user-pool-id", "p"],
            &["ecs", "list-task-definitions"],
            &["ec2", "describe-instances"],
            &["amplify", "list-jobs", "--app-id", "a", "--branch-name", "b"],
        ] {
            assert_eq!(aws(a), PolicyDecision::Allow, "argv={a:?}");
        }
    }

    #[test]
    fn sts_web_identity_and_saml_are_denied() {
        for a in [
            &["sts", "assume-role-with-web-identity", "--role-arn", "a", "--web-identity-token", "t"][..],
            &["sts", "assume-role-with-saml", "--role-arn", "a", "--saml-assertion", "x"],
            &["--output", "json", "sts", "assume-role-with-web-identity", "--role-arn", "a"],
            &["--output", "json", "sts", "assume-role-with-saml", "--role-arn", "a"],
        ] {
            assert!(matches!(aws(a), PolicyDecision::Deny { .. }), "argv={a:?}");
        }
    }

    // A typo'd or duplicated row would silently never match.
    #[test]
    fn table_is_well_formed() {
        let lower = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
        let mut seen = std::collections::HashSet::new();
        for (service, ops, when, why) in SECRET_READS {
            assert!(lower(service), "{service}");
            assert!(!why.is_empty(), "{service}");
            if let UnlessFlag(f) = when {
                assert!(f.starts_with("--"), "{service}: {f}");
            }
            for op in *ops {
                assert!(lower(op), "{service} {op}");
                assert!(seen.insert((*service, *op)), "duplicate {service} {op}");
            }
        }
    }
}
