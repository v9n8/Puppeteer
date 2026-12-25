use super::*;

fn argv(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|s| s.to_string()).collect()
}

// ---- deny ----
#[test]
fn deny_gh_auth_token() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["auth", "token"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_gh_auth_status_show_token() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["auth", "status", "--show-token"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_gh_auth_setup_git() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["auth", "setup-git"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_gh_auth_login_logout() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["auth", "login"])),
        PolicyDecision::Deny { .. }
    ));
    assert!(matches!(
        evaluate_policy("gh", &argv(&["auth", "logout"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_gh_secret_and_sshkey() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["secret", "set", "FOO"])),
        PolicyDecision::Deny { .. }
    ));
    assert!(matches!(
        evaluate_policy("gh", &argv(&["ssh-key", "add"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_glab_auth_token() {
    assert!(matches!(
        evaluate_policy("glab", &argv(&["auth", "token"])),
        PolicyDecision::Deny { .. }
    ));
}

// ---- allow ----
#[test]
fn allow_gh_pr_list() {
    assert_eq!(
        evaluate_policy("gh", &argv(&["pr", "list"])),
        PolicyDecision::Allow
    );
}

#[test]
fn allow_gh_read_variants() {
    for a in [
        &["pr", "view"][..],
        &["pr", "diff"][..],
        &["pr", "status"][..],
        &["pr", "checks"][..],
        &["issue", "list"][..],
        &["issue", "view"][..],
        &["repo", "view"][..],
        &["run", "list"][..],
    ] {
        assert_eq!(
            evaluate_policy("gh", &argv(a)),
            PolicyDecision::Allow,
            "argv={:?}",
            a
        );
    }
}

#[test]
fn allow_glab_mr_list() {
    assert_eq!(
        evaluate_policy("glab", &argv(&["mr", "list"])),
        PolicyDecision::Allow
    );
}

#[test]
fn allow_diff_and_view_with_flags() {
    // Reading a PR/MR from a pasted link must not pop a modal.
    assert_eq!(
        evaluate_policy("gh", &argv(&["pr", "diff", "42"])),
        PolicyDecision::Allow
    );
    assert_eq!(
        evaluate_policy("glab", &argv(&["mr", "diff", "42"])),
        PolicyDecision::Allow
    );
    assert_eq!(
        evaluate_policy("gh", &argv(&["pr", "view", "42", "--comments"])),
        PolicyDecision::Allow
    );
}

#[test]
fn allow_git_read_transport() {
    for s in ["fetch", "pull", "clone", "status", "log", "diff"] {
        assert_eq!(
            evaluate_policy("git", &argv(&[s])),
            PolicyDecision::Allow,
            "git {s}"
        );
    }
}

#[test]
fn allow_git_credential() {
    // credential helper protocol must be Allow (not Ask) so it never pops a
    // modal mid-fetch; host allowlist is the real gate.
    for a in [
        &["credential", "get"][..],
        &["credential", "store"][..],
        &["credential", "erase"][..],
    ] {
        assert_eq!(
            evaluate_policy("git", &argv(a)),
            PolicyDecision::Allow,
            "argv={a:?}"
        );
    }
}

#[test]
fn allow_aws_read_commands() {
    assert_eq!(
        evaluate_policy("aws", &argv(&["sts", "get-caller-identity"])),
        PolicyDecision::Allow
    );
    assert_eq!(
        evaluate_policy("aws", &argv(&["ec2", "describe-instances"])),
        PolicyDecision::Allow
    );
    assert_eq!(
        evaluate_policy("aws", &argv(&["credential", "get"])),
        PolicyDecision::Allow
    );
    assert_eq!(
        evaluate_policy("aws", &argv(&["s3", "ls"])),
        PolicyDecision::Allow
    );
}

// ---- ask ----
#[test]
fn ask_gh_pr_create() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["pr", "create", "--title", "x"])),
        PolicyDecision::Ask { .. }
    ));
}

#[test]
fn ask_aws_write_commands() {
    assert!(matches!(
        evaluate_policy("aws", &argv(&["ec2", "terminate-instances"])),
        PolicyDecision::Ask { .. }
    ));
    assert!(matches!(
        evaluate_policy("aws", &argv(&["s3", "sync", ".", "s3://bucket"])),
        PolicyDecision::Ask { .. }
    ));
}

#[test]
fn deny_aws_credential_commands() {
    assert!(matches!(
        evaluate_policy("aws", &argv(&["configure"])),
        PolicyDecision::Deny { .. }
    ));
    assert!(matches!(
        evaluate_policy("aws", &argv(&["iam", "create-access-key"])),
        PolicyDecision::Deny { .. }
    ));
    assert!(matches!(
        evaluate_policy("aws", &argv(&["sts", "get-session-token"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_aws_get_commands_that_mint_credentials() {
    for a in [
        &["sts", "get-federation-token", "--name", "x"][..],
        &["sso", "get-role-credentials", "--role-name", "r", "--account-id", "1"][..],
        &["cognito-identity", "get-credentials-for-identity", "--identity-id", "i"][..],
        &["cognito-identity", "get-open-id-token", "--identity-id", "i"][..],
        &["cognito-identity", "get-open-id-token-for-developer-identity", "--identity-pool-id", "p"][..],
        // Global flags (and their values) in front must not hide the operation.
        &["--region", "us-east-1", "sts", "get-federation-token", "--name", "x"][..],
        &["sts", "--output", "json", "assume-role", "--role-arn", "a"][..],
    ] {
        assert!(
            matches!(evaluate_policy("aws", &argv(a)), PolicyDecision::Deny { .. }),
            "argv={a:?}"
        );
    }
}

#[test]
fn ask_aws_get_commands_that_read_secrets() {
    for a in [
        &["secretsmanager", "get-secret-value", "--secret-id", "prod/db"][..],
        &["ssm", "get-parameter", "--name", "x", "--with-decryption"][..],
        &["ssm", "get-parameters", "--names", "a", "b", "--with-decryption"][..],
        &["ssm", "get-parameters-by-path", "--path", "/", "--with-decryption"][..],
        &["ssm", "get-parameter-history", "--name", "x", "--with-decryption"][..],
        // The CLI accepts unique abbreviations, and `--cli-input-*` can set
        // `WithDecryption` without the flag.
        &["ssm", "get-parameter", "--name", "x", "--with-decr"][..],
        &["ssm", "get-parameter", "--with-decryption", "--no-with-decryption", "--name", "x"][..],
        &["ssm", "get-parameter", "--cli-input-json", "file://p.json"][..],
        &["ssm", "get-parameter", "--cli-input-yaml=file://p.yaml"][..],
        &["ecr", "get-login-password"][..],
        &["ecr", "get-authorization-token"][..],
        &["ecr-public", "get-login-password"][..],
        &["eks", "get-token", "--cluster-name", "c"][..],
        &["codeartifact", "get-authorization-token", "--domain", "d"][..],
        &["kms", "decrypt", "--ciphertext-blob", "fileb://x"][..],
        &["redshift", "get-cluster-credentials", "--cluster-identifier", "c"][..],
        &["redshift-serverless", "get-credentials", "--workgroup-name", "w"][..],
        &["lightsail", "get-instance-access-details", "--instance-name", "i"][..],
        &["lambda", "get-function", "--function-name", "f"][..],
        &["lambda", "get-function-configuration", "--function-name", "f"][..],
        &["ec2", "get-password-data", "--instance-id", "i-1"][..],
        &["apigateway", "get-api-key", "--api-key", "k", "--include-value"][..],
        &["apigateway", "get-api-key", "--api-key", "k", "--include-val"][..],
        &["apigateway", "get-api-key", "--cli-input-json", "file://k.json"][..],
        &["apigateway", "get-api-keys", "--include-values"][..],
        &["apigateway", "get-api-keys", "--include-value"][..],
        &["--region", "us-east-1", "secretsmanager", "get-secret-value", "--secret-id", "x"][..],
        &["--region=us-east-1", "secretsmanager", "get-secret-value", "--secret-id", "x"][..],
    ] {
        assert!(
            matches!(evaluate_policy("aws", &argv(a)), PolicyDecision::Ask { .. }),
            "argv={a:?}"
        );
    }
}

#[test]
fn allow_aws_reads_that_reveal_no_secret() {
    for a in [
        &["ec2", "describe-instances"][..],
        &["s3", "ls"][..],
        &["ssm", "get-parameter", "--name", "x"][..],
        &["ssm", "get-parameter", "--name", "x", "--no-with-decryption"][..],
        &["ssm", "get-parameters-by-path", "--path", "/app"][..],
        &["secretsmanager", "list-secrets"][..],
        &["apigateway", "get-api-key", "--api-key", "k"][..],
        &["apigateway", "get-api-keys"][..],
        &["--region", "us-east-1", "ec2", "describe-instances"][..],
        &["--debug", "--output=json", "ec2", "describe-instances"][..],
        &["ec2", "--reg", "us-east-1", "describe-instances"][..],
    ] {
        assert_eq!(evaluate_policy("aws", &argv(a)), PolicyDecision::Allow, "argv={a:?}");
    }
}

// The CLI lets a global flag (also abbreviated) sit between service and
// operation and consumes its value; a read-looking value must not stand in
// for the operation that really runs.
#[test]
fn aws_global_flag_value_is_not_the_operation() {
    for a in [
        &["secretsmanager", "--ca-bundle", "list-certs", "get-secret-value", "--secret-id", "x"][..],
        &["secretsmanager", "--ca", "list-certs", "get-secret-value", "--secret-id", "x"][..],
        &["ec2", "--query", "describe-x", "terminate-instances", "--instance-ids", "i-1"][..],
        // Unknown flags before the operation: cannot tell what the CLI does
        // with them, so never auto-allow.
        &["ec2", "--dry-run", "describe-instances"][..],
        &["--", "ec2", "describe-instances"][..],
    ] {
        assert_ne!(evaluate_policy("aws", &argv(a)), PolicyDecision::Allow, "argv={a:?}");
    }
}

#[test]
fn allow_terraform_read_and_plan() {
    for a in [
        &[][..],
        &["-version"][..],
        &["init"][..],
        &["init", "-reconfigure"][..],
        &["-chdir=envs/dev", "plan", "-out=tfplan"][..],
        &["plan", "-destroy"][..],
        &["validate"][..],
        &["fmt", "-check"][..],
        &["show", "tfplan"][..],
        &["output"][..],
        &["output", "vpc_id"][..],
        &["show"][..],
        &["state", "list"][..],
        &["state", "show", "aws_s3_bucket.this"][..],
        &["workspace", "select", "dev"][..],
    ] {
        assert_eq!(
            evaluate_policy("terraform", &argv(a)),
            PolicyDecision::Allow,
            "argv={a:?}"
        );
    }
}

#[test]
fn ask_terraform_mutations() {
    for a in [
        &["apply", "tfplan"][..],
        &["apply", "-auto-approve"][..],
        &["-chdir=envs/dev", "destroy"][..],
        &["import", "aws_s3_bucket.this", "bucket"][..],
        &["refresh"][..],
        &["taint", "aws_instance.web"][..],
        &["force-unlock", "abc"][..],
        &["state", "rm", "aws_s3_bucket.this"][..],
        &["state", "mv", "a", "b"][..],
        &["state", "push", "x.tfstate"][..],
        &["workspace", "delete", "dev"][..],
        &["init", "-migrate-state"][..],
        &["init", "-force-copy"][..],
        &["login"][..],
        &["test"][..],
        &["test", "-filter=tests/a.tftest.hcl"][..],
        &["state", "pull"][..],
        &["output", "-json"][..],
        &["output", "-raw", "db_password"][..],
        &["output", "--json"][..],
        &["show", "-json"][..],
        &["show", "-json", "tfplan"][..],
    ] {
        assert!(
            matches!(
                evaluate_policy("terraform", &argv(a)),
                PolicyDecision::Ask { .. }
            ),
            "argv={a:?} must Ask"
        );
    }
}

// ---- az ----

#[test]
fn allow_az_reads() {
    for a in [
        &[][..],
        &["--version"][..],
        &["version"][..],
        &["account", "show"][..],
        &["account", "list", "-o", "table"][..],
        &["group", "list"][..],
        &["vm", "list", "--resource-group", "show"][..],
        &["vm", "list", "--resource-group", "create"][..],
        &["vm", "show", "-g", "rg", "-n", "delete"][..],
        &["storage", "account", "show", "-n", "x"][..],
        &["group", "exists", "-n", "rg"][..],
        &["vm", "list-sizes", "-l", "japaneast"][..],
        &["webapp", "show-something"][..],
        &["keyvault", "secret", "list", "--vault-name", "kv"][..],
        &["keyvault", "key", "show", "--vault-name", "kv", "-n", "k"][..],
        &["keyvault", "list"][..],
        &["keyvault", "show", "-n", "kv"][..],
        &["vm", "list", "-o", "json", "--query", "[].name"][..],
        &["vm", "list", "--subscription", "sub-1"][..],
        &["graph", "query", "-q", "Resources"][..],
        &["vm", "create", "--help"][..],
        &["ACCOUNT", "SHOW"][..],
    ] {
        assert_eq!(
            evaluate_policy("az", &argv(a)),
            PolicyDecision::Allow,
            "argv={a:?}"
        );
    }
}

#[test]
fn deny_az_credential_and_session() {
    for a in [
        &["login"][..],
        &["login", "--tenant", "contoso.onmicrosoft.com"][..],
        &["logout"][..],
        &["account", "get-access-token"][..],
        &["account", "get-access-token", "--resource", "https://management.azure.com"][..],
        &["Account", "Get-Access-Token"][..],
        &["--only-show-errors", "account", "get-access-token"][..],
        &["-o", "json", "account", "get-access-token"][..],
        &["--output=json", "account", "get-access-token"][..],
        &["--query", "accessToken", "account", "get-access-token"][..],
        &["account", "--debug", "get-access-token"][..],
        &["--subscription", "x", "login"][..],
        &["account", "get-access-token", "--help"][..],
        &["account", "set", "--subscription", "other"][..],
        &["account", "clear"][..],
        &["ad", "sp", "credential", "reset", "--id", "x"][..],
        &["ad", "app", "credential", "reset", "--id", "x"][..],
        &["ad", "sp", "create-for-rbac", "-n", "x"][..],
        &["keyvault", "secret", "show", "--vault-name", "kv", "-n", "s"][..],
        &["keyvault", "secret", "download", "--vault-name", "kv", "-n", "s", "-f", "o"][..],
    ] {
        assert!(
            matches!(evaluate_policy("az", &argv(a)), PolicyDecision::Deny { .. }),
            "argv={a:?} must Deny"
        );
    }
}

#[test]
fn ask_az_secret_reads_writes_and_unknown() {
    for a in [
        &["storage", "account", "keys", "list", "-n", "x"][..],
        &["cosmosdb", "keys", "list", "-n", "x", "-g", "rg"][..],
        &["redis", "list-keys", "-n", "x", "-g", "rg"][..],
        &["storage", "account", "show-connection-string", "-n", "x"][..],
        &["acr", "credential", "show", "-n", "x"][..],
        &["webapp", "deployment", "list-publishing-profiles", "-n", "x"][..],
        &["webapp", "config", "appsettings", "list", "-n", "x", "-g", "rg"][..],
        &["aks", "get-credentials", "-n", "x", "-g", "rg"][..],
        &["storage", "container", "generate-sas", "-n", "c"][..],
        &["rest", "--method", "get", "--url", "https://x"][..],
        &["group", "create", "-n", "rg", "-l", "japaneast"][..],
        &["vm", "delete", "-g", "rg", "-n", "list"][..],
        &["vm", "start", "-g", "rg", "-n", "x"][..],
        &["role", "assignment", "create"][..],
        &["deployment", "group", "create", "-g", "rg"][..],
        &["keyvault", "purge", "-n", "kv"][..],
        &["config", "set", "core.output=table"][..],
        &["extension", "add", "-n", "x"][..],
        &["find", "vm"][..],
        &["--only-show-errors", "account", "show"][..],
        &["vm", "delete", "-o", "json", "list"][..],
        &["list"][..],
        &["staticwebapp", "secrets", "list", "-n", "x"][..],
        &["communication", "list-key", "-n", "x"][..],
        &["iot", "hub", "policy", "list", "-n", "x"][..],
        &["keyvault", "secret", "show-deleted", "--vault-name", "kv", "-n", "s"][..],
        &["monitor", "app-insights", "component", "show", "-a", "x"][..],
        &["sql", "server", "show-connection-string", "-n", "x"][..],
        &["aks", "get-credentials", "-n", "x"][..],
        &["webapp", "config", "connection-string", "list", "-n", "x"][..],
        &["storage", "account", "generate-sas"][..],
        &["identity", "federated-credential", "list"][..],
    ] {
        assert!(
            matches!(evaluate_policy("az", &argv(a)), PolicyDecision::Ask { .. }),
            "argv={a:?} must Ask"
        );
    }
}

#[test]
fn az_command_path_skips_global_flags_and_values() {
    let (p, inter) = az_command_path(&argv(&["vm", "list", "--resource-group", "show"]));
    assert_eq!(p, vec!["vm", "list"]);
    assert!(!inter);
    let (p, inter) = az_command_path(&argv(&["-o", "json", "account", "show"]));
    assert_eq!(p, vec!["account", "show"]);
    assert!(inter);
    let (p, _) = az_command_path(&argv(&["--query=[0]", "group", "list", "-g", "x"]));
    assert_eq!(p, vec!["group", "list"]);
}

#[test]
fn az_subscription_arg_forms() {
    assert_eq!(
        az_subscription_arg(&argv(&["vm", "list", "--subscription", "Prod"])).as_deref(),
        Some("Prod")
    );
    assert_eq!(
        az_subscription_arg(&argv(&["vm", "list", "--subscription=abc"])).as_deref(),
        Some("abc")
    );
    assert!(az_subscription_arg(&argv(&["vm", "list"])).is_none());
}

#[test]
fn terraform_external_code_escalates_evaluating_commands() {
    let hits = vec!["main.tf:data.external".to_string(), "modules/x/a.tf:local-exec".to_string()];
    for a in [&["plan"][..], &["-chdir=env", "validate"][..], &["plan", "-out=p"][..]] {
        let d = escalate_terraform_external_code(
            evaluate_policy("terraform", &argv(a)),
            &argv(a),
            true,
            &hits,
        );
        match d {
            PolicyDecision::Ask { reason } => {
                assert!(reason.contains("data.external in main.tf"), "{reason}");
                assert!(reason.contains("local-exec in modules/x/a.tf"), "{reason}");
            }
            other => panic!("argv={a:?} must Ask, got {other:?}"),
        }
    }
}

#[test]
fn terraform_external_code_leaves_other_cases() {
    // No external code → unchanged Allow.
    let a = argv(&["plan"]);
    assert_eq!(
        escalate_terraform_external_code(PolicyDecision::Allow, &a, false, &[]),
        PolicyDecision::Allow
    );
    // Non-evaluating commands stay Allow even with external code.
    for c in [&["init"][..], &["fmt"][..], &["state", "list"][..], &["version"][..]] {
        assert_eq!(
            escalate_terraform_external_code(PolicyDecision::Allow, &argv(c), true, &[]),
            PolicyDecision::Allow,
            "argv={c:?}"
        );
    }
    // Deny/Ask are never softened or rewritten.
    let deny = PolicyDecision::Deny { reason: "x".into() };
    assert_eq!(
        escalate_terraform_external_code(deny.clone(), &a, true, &[]),
        deny
    );
    let ask_d = PolicyDecision::Ask { reason: "y".into() };
    assert_eq!(
        escalate_terraform_external_code(ask_d.clone(), &argv(&["apply"]), true, &[]),
        ask_d
    );
    // Flag without hits still asks, with a generic reason.
    assert!(matches!(
        escalate_terraform_external_code(PolicyDecision::Allow, &a, true, &[]),
        PolicyDecision::Ask { .. }
    ));
}

#[test]
fn ask_gh_api() {
    for call in [
        &["graphql", "-f", "query=x"][..],
        &["api", "repos/o/r/issues/1/comments", "-f", "body=hi"],
        &["api", "repos/o/r/issues/1/comments", "--raw-field=body=hi"],
        &["api", "-X", "PATCH", "repos/o/r/issues/1"],
        &["api", "--method=DELETE", "repos/o/r/issues/comments/9"],
        &["api", "-XPOST", "repos/o/r/labels"],
        &["api", "repos/o/r/issues", "--input", "body.json"],
        &["api", "repos/o/r", "-H", "X-HTTP-Method-Override: DELETE"],
        &["api", "graphql", "-f", "query=mutation { addComment(input: {}) { clientMutationId } }"],
        &["api", "graphql", "-F", "query=@q.graphql"],
        &["api", "graphql", "-X", "GET", "-f", "query=query { viewer { login } }"],
        &["api", "graphql"],
        &["api", "repos/o/r", "--some-new-flag"],
        &["api", "repos/o/r", "repos/o/other"],
        &["api"],
        &["api", "repos/o/r", "-ä"],
    ] {
        assert!(matches!(evaluate_policy("gh", &argv(call)), PolicyDecision::Ask { .. }), "{call:?}");
    }
}

#[test]
fn allow_gh_api_reads() {
    for call in [
        &["api", "/user"][..],
        &["api", "repos/o/r/issues/1251/comments", "--jq", ".[] | select(.body|contains(\"@q\"))"],
        &["api", "repos/o/r/issues/948/comments", "--paginate", "-q", ".[].id"],
        &["api", "-X", "GET", "search/issues", "-f", "q=repo:o/r is:open"],
        &["api", "--method=head", "repos/o/r"],
        &["api", "rate_limit", "--jq=.resources.core"],
        &["api", "graphql", "-f", "query=query { repository(owner: $o, name: $n) { id } }", "-F", "o=me", "-f", "n=r"],
        &["api", "graphql", "--paginate", "-fquery={ viewer { login } }"],
    ] {
        assert_eq!(evaluate_policy("gh", &argv(call)), PolicyDecision::Allow, "{call:?}");
    }
    assert_eq!(evaluate_policy("glab", &argv(&["api", "projects/1/issues"])), PolicyDecision::Allow);
    assert!(matches!(
        evaluate_policy("glab", &argv(&["api", "-X", "POST", "projects/1/issues"])),
        PolicyDecision::Ask { .. }
    ));
}

#[test]
fn ask_git_push() {
    assert!(matches!(
        evaluate_policy("git", &argv(&["push", "origin", "main"])),
        PolicyDecision::Ask { .. }
    ));
}

// ---- unknown -> Ask (never silent-Allow) ----
#[test]
fn ask_unknown_subcommand() {
    assert!(matches!(
        evaluate_policy("gh", &argv(&["gist", "create"])),
        PolicyDecision::Ask { .. }
    ));
    assert!(matches!(
        evaluate_policy("git", &argv(&["reflog"])),
        PolicyDecision::Ask { .. }
    ));
    // bare auth status (no --show-token) is sensitive → Ask, not Allow
    assert!(matches!(
        evaluate_policy("gh", &argv(&["auth", "status"])),
        PolicyDecision::Ask { .. }
    ));
    // unknown tool → Ask
    assert!(matches!(
        evaluate_policy("hub", &argv(&["pr", "list"])),
        PolicyDecision::Ask { .. }
    ));
}

// ---- case-insensitive subcommand/action matching ----
#[test]
fn deny_gh_auth_token_case_insensitive() {
    // Upper-case must resolve to the same Deny as lower-case.
    for a in [
        &["AUTH", "TOKEN"][..],
        &["Auth", "Token"][..],
        &["auth", "TOKEN"][..],
        &["AUTH", "token"][..],
    ] {
        assert!(
            matches!(evaluate_policy("gh", &argv(a)), PolicyDecision::Deny { .. }),
            "argv={a:?} must Deny (used to reach Ask)"
        );
    }
}

#[test]
fn deny_auth_status_show_token_case_insensitive() {
    // Positionals uppercased, flag kept verbatim → still Deny.
    assert!(matches!(
        evaluate_policy("gh", &argv(&["AUTH", "STATUS", "--show-token"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn deny_glab_and_secret_groups_case_insensitive() {
    assert!(matches!(
        evaluate_policy("glab", &argv(&["AUTH", "Token"])),
        PolicyDecision::Deny { .. }
    ));
    assert!(matches!(
        evaluate_policy("gh", &argv(&["Secret", "set", "FOO"])),
        PolicyDecision::Deny { .. }
    ));
    assert!(matches!(
        evaluate_policy("gh", &argv(&["SSH-KEY", "add"])),
        PolicyDecision::Deny { .. }
    ));
}

#[test]
fn allow_read_case_insensitive_still_allows() {
    // No regression for the allow path under mixed case.
    assert_eq!(
        evaluate_policy("gh", &argv(&["PR", "List"])),
        PolicyDecision::Allow
    );
}
