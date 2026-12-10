//! Whether a `gh api` / `glab api` call only reads, and if not, the first
//! reason why. The reason is what the user, the audit log and the agent see, so
//! it names the real cause (an unknown flag, a body from a file, ...) instead of
//! a blanket "backdoor".

use crate::runs::broker::token::host_matches;

/// One thing that keeps an `api` call from being a plain read. Declared in the
/// order the reason reports them: `min()` over a call's causes is the one shown.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApiCause {
    /// A flag this check does not know, so it cannot tell what the flag does.
    UnknownFlag(String),
    FlagWithoutValue(String),
    /// `-F k=@file` or `--input`: the body comes from a file or stdin.
    BodyFromFile,
    MethodOverride,
    TwoEndpoints,
    NoEndpoint,
    GraphqlMutation,
    GraphqlMethod(String),
    GraphqlNoQuery,
    RestMethod(String),
    /// No `api` group (e.g. `gh graphql ...`).
    NotApi,
}

impl ApiCause {
    /// Stable code the UI translates; `reason_parts` maps the English text back to it.
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownFlag(_) => "apiUnknownFlag",
            Self::FlagWithoutValue(_) => "apiFlagNoValue",
            Self::BodyFromFile => "apiBodyFromFile",
            Self::MethodOverride => "apiMethodOverride",
            Self::TwoEndpoints => "apiTwoEndpoints",
            Self::NoEndpoint => "apiNoEndpoint",
            Self::GraphqlMutation => "graphqlMutation",
            Self::GraphqlMethod(_) => "graphqlMethod",
            Self::GraphqlNoQuery => "graphqlNoQuery",
            Self::RestMethod(_) => "restMethod",
            Self::NotApi => "apiBackdoor",
        }
    }

    pub fn params(&self) -> Vec<(&'static str, String)> {
        match self {
            Self::UnknownFlag(f) | Self::FlagWithoutValue(f) => vec![("flag", f.clone())],
            Self::GraphqlMethod(m) | Self::RestMethod(m) => vec![("method", m.clone())],
            _ => Vec::new(),
        }
    }

    /// The policy's English `Ask` reason for this cause.
    pub fn english(&self) -> String {
        let what = match self {
            Self::UnknownFlag(f) => format!("unknown flag `{f}`: can't confirm the call only reads"),
            Self::FlagWithoutValue(f) => format!("flag `{f}` has no value"),
            Self::BodyFromFile => "the request body is read from a file or stdin".into(),
            Self::MethodOverride => "a method-override header can change the HTTP method".into(),
            Self::TwoEndpoints => "more than one endpoint".into(),
            Self::NoEndpoint => "no endpoint given".into(),
            Self::GraphqlMutation => "the GraphQL query contains a mutation".into(),
            Self::GraphqlMethod(m) => format!("GraphQL sent with method {m}"),
            Self::GraphqlNoQuery => "GraphQL call without a query= field".into(),
            Self::RestMethod(m) => format!("REST method {m} is not a read"),
            Self::NotApi => "api/graphql is an unrestricted backdoor".into(),
        };
        format!("{what} — needs confirmation")
    }
}

/// Every cause that keeps `argv` (after the tool name) from being a read: a
/// REST call whose method is GET or HEAD (GET unless `-X` says otherwise or a
/// body field makes it POST), or a GraphQL call whose `query` fields hold no
/// mutation. Fail-closed: an unknown flag, a body read from a file or stdin, a
/// method override header or a second endpoint is a cause. The walk does not
/// stop at the first cause, so the reported one follows the enum order rather
/// than the token order; an unknown flag is taken as value-less to go on.
pub fn causes(argv: &[String]) -> Vec<ApiCause> {
    let Some(rest) = api_args(argv) else {
        return vec![ApiCause::NotApi];
    };
    let mut found = Vec::new();
    let mut endpoint: Option<&str> = None;
    let mut method: Option<String> = None;
    let mut fields: Vec<&str> = Vec::new();
    walk(rest, |step| match step {
        Step::Endpoint(token) => {
            if endpoint.is_some() {
                found.push(ApiCause::TwoEndpoints);
            } else {
                endpoint = Some(token);
            }
        }
        Step::Unknown(flag) => found.push(ApiCause::UnknownFlag(flag.chars().take(40).collect())),
        Step::NoValue(flag) => found.push(ApiCause::FlagWithoutValue(flag.to_string())),
        Step::Flag(flag, value) => match flag {
            "--input" => found.push(ApiCause::BodyFromFile),
            "-X" | "--method" => method = Some(value.to_ascii_uppercase()),
            "-F" | "--field" if value.split_once('=').is_some_and(|(_, v)| v.starts_with('@')) => {
                found.push(ApiCause::BodyFromFile)
            }
            "-f" | "--raw-field" | "-F" | "--field" => fields.push(value),
            "-H" | "--header" if value.to_ascii_lowercase().contains("method-override") => {
                found.push(ApiCause::MethodOverride)
            }
            _ => {}
        },
    });
    let Some(endpoint) = endpoint else {
        found.push(ApiCause::NoEndpoint);
        return found;
    };
    if endpoint.trim_start_matches('/').eq_ignore_ascii_case("graphql") {
        let queries: Vec<&str> = fields.iter().filter_map(|f| f.strip_prefix("query=")).collect();
        if queries.iter().any(|q| q.to_ascii_lowercase().contains("mutation")) {
            found.push(ApiCause::GraphqlMutation);
        }
        if let Some(m) = method.filter(|m| m != "POST") {
            found.push(ApiCause::GraphqlMethod(m));
        }
        if queries.is_empty() {
            found.push(ApiCause::GraphqlNoQuery);
        }
        return found;
    }
    let method = method.unwrap_or_else(|| if fields.is_empty() { "GET" } else { "POST" }.to_string());
    if method != "GET" && method != "HEAD" {
        found.push(ApiCause::RestMethod(method));
    }
    found
}

pub fn is_read(argv: &[String]) -> bool {
    causes(argv).is_empty()
}

pub fn first_cause(argv: &[String]) -> Option<ApiCause> {
    causes(argv).into_iter().min()
}

/// The `Ask` reason for an `api` / `graphql` call that is not a read.
pub fn ask_reason(argv: &[String]) -> String {
    first_cause(argv).unwrap_or(ApiCause::NotApi).english()
}

const HOST_UNREADABLE: &str = "`api` names a host that cannot be checked";
const TWO_HOSTS: &str = "`api` names more than one host";
const HOSTNAME_FIRST: &str = "`--hostname` must come after `api`";

/// The host an `api` call names itself: every `--hostname` value (also one
/// written before `api`), every endpoint that is an absolute URL
/// (`scheme://host/...` or `//host/...`, leading spaces ignored) and a `Host:`
/// header, lower-cased without port or trailing dot. `Ok(None)` when it names
/// none. `Err` (a Deny reason) when a named host is not a plain `name[:port]`
/// or two different hosts are named: the CLI's own URL parser could then call
/// a host other than the one checked here.
pub fn named_host(argv: &[String]) -> Result<Option<String>, String> {
    let mut named = Vec::new();
    let lead = before_api(argv);
    for (i, a) in lead.iter().enumerate() {
        if a == "--hostname" {
            named.push(lead.get(i + 1).and_then(|v| plain_host(v, false)));
        } else if let Some(v) = a.strip_prefix("--hostname=") {
            named.push(plain_host(v, false));
        }
    }
    walk(api_args(argv).unwrap_or_default(), |step| match step {
        Step::Flag("--hostname", value) => named.push(plain_host(value, false)),
        Step::Flag("-H" | "--header", value) => {
            if let Some((_, v)) = value.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("host")) {
                named.push(plain_host(v, false));
            }
        }
        Step::Endpoint(e) => {
            if let Some(after) = url_after_scheme(e.trim_start()) {
                named.push(plain_host(after, true));
            }
        }
        _ => {}
    });
    let mut host: Option<String> = None;
    for h in named {
        let h = h.ok_or(HOST_UNREADABLE)?;
        if host.as_ref().is_some_and(|prev| *prev != h) {
            return Err(TWO_HOSTS.into());
        }
        host = Some(h);
    }
    Ok(host)
}

/// The Deny reason for a gh / glab call whose named host must not get the
/// account's token. The policy asks it for every call, before its read and Ask
/// checks: a Bypass run approves every Ask, and in `--hostname x api` the group
/// it sees is `x`. Denied: a `--hostname` before `api` (the CLI applies it to
/// `api`, but the read check only reads what follows `api`), an unreadable
/// host, two hosts, and for gh any host but github.com (a GitHub account is a
/// github.com one). glab's readable host picks the account for that host
/// (`exec::plan::glab_target_host`), or none.
pub fn host_deny(argv: &[String], is_glab: bool) -> Option<String> {
    if before_api(argv).iter().any(|a| a == "--hostname" || a.starts_with("--hostname=")) {
        return Some(HOSTNAME_FIRST.into());
    }
    match named_host(argv) {
        Err(reason) => Some(reason),
        Ok(Some(h)) if !is_glab && !host_matches(&h, "github.com") => {
            Some(format!("`api` targets {h}: the GitHub token is only sent to github.com"))
        }
        Ok(_) => None,
    }
}

/// What follows `scheme://` or `//` when `endpoint` is an absolute URL. A
/// `://` later on (`search?q=https://x`) is not a scheme: the part before it
/// holds a `/`, `?` or `=`.
fn url_after_scheme(endpoint: &str) -> Option<&str> {
    if let Some(after) = endpoint.strip_prefix("//") {
        return Some(after);
    }
    let (scheme, after) = endpoint.split_once("://")?;
    let mut chars = scheme.chars();
    let ok = chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c));
    ok.then_some(after)
}

/// `name[:port]` → `name`, lower-cased, trailing dot dropped; `None` for
/// anything else (empty, userinfo `a@b`, IPv6 `[::1]`, `?`, `\`, ...). For a URL
/// the authority ends at the first `/`, `?` or `#`.
fn plain_host(raw: &str, is_url: bool) -> Option<String> {
    let authority = if is_url { raw.split(['/', '?', '#']).next().unwrap_or("") } else { raw.trim() };
    let (name, port) = match authority.rsplit_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (authority, None),
    };
    if port.is_some_and(|p| p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let name = name.strip_suffix('.').unwrap_or(&name);
    let ok = !name.is_empty()
        && name.len() <= 253
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-');
    ok.then(|| name.to_string())
}

/// The args before the first `api` token; empty when there is none.
fn before_api(argv: &[String]) -> &[String] {
    argv.iter().position(|a| a.eq_ignore_ascii_case("api")).map_or(&[], |i| &argv[..i])
}

/// The args after `api`; `None` when the first positional is not `api`.
fn api_args(argv: &[String]) -> Option<&[String]> {
    let start = argv.iter().position(|a| !a.starts_with('-'))?;
    argv[start].eq_ignore_ascii_case("api").then(|| &argv[start + 1..])
}

/// One token (or flag + value) of an `api` call, as both `causes` and
/// `named_host` read it, so a value a flag takes is never seen as an endpoint.
enum Step<'a> {
    Endpoint(&'a str),
    Flag(&'a str, &'a str),
    Unknown(&'a str),
    /// A known flag at the end without its value; the walk stops there.
    NoValue(&'a str),
}

/// Walk the args after `api`. An unknown flag is taken as value-less to go on.
fn walk<'a>(rest: &'a [String], mut on: impl FnMut(Step<'a>)) {
    let mut i = 0;
    while i < rest.len() {
        let token = rest[i].as_str();
        i += 1;
        if !token.starts_with('-') {
            on(Step::Endpoint(token));
            continue;
        }
        // `--flag=value`, `-Xvalue` or `--flag value`.
        let (flag, attached) = match token.split_once('=') {
            Some((f, v)) if token.starts_with("--") => (f, Some(v)),
            _ if !token.starts_with("--") && token.len() > 2 && token.is_char_boundary(2) => {
                (&token[..2], Some(&token[2..]))
            }
            _ => (token, None),
        };
        match flag {
            "--paginate" | "--slurp" | "-i" | "--include" | "--silent" | "--verbose" => continue,
            "-X" | "--method" | "-f" | "--raw-field" | "-F" | "--field" | "-H" | "--header" | "-q" | "--jq"
            | "-t" | "--template" | "--hostname" | "--cache" | "-p" | "--preview" | "--input" => {}
            _ => {
                on(Step::Unknown(flag));
                continue;
            }
        }
        let value = match attached {
            Some(v) => v,
            None if i < rest.len() => {
                i += 1;
                rest[i - 1].as_str()
            }
            None => {
                on(Step::NoValue(flag));
                return;
            }
        };
        on(Step::Flag(flag, value));
    }
}

#[cfg(test)]
mod tests {
    use super::super::{evaluate_policy, PolicyDecision};
    use super::*;

    fn code(parts: &[&str]) -> Option<&'static str> {
        let argv: Vec<String> = parts.iter().map(|s| s.to_string()).collect();
        first_cause(&argv).map(|c| c.code())
    }

    fn cause(parts: &[&str]) -> Option<ApiCause> {
        let argv: Vec<String> = parts.iter().map(|s| s.to_string()).collect();
        first_cause(&argv)
    }

    #[test]
    fn unknown_flag_is_named() {
        assert_eq!(cause(&["api", "repos/o/r", "-c"]), Some(ApiCause::UnknownFlag("-c".into())));
    }

    #[test]
    fn flag_without_value() {
        assert_eq!(code(&["api", "repos/o/r", "-q"]), Some("apiFlagNoValue"));
    }

    #[test]
    fn body_from_file_field_or_input() {
        assert_eq!(code(&["api", "repos/o/r/issues", "-F", "body=@notes.md"]), Some("apiBodyFromFile"));
        assert_eq!(code(&["api", "repos/o/r", "--input", "b.json"]), Some("apiBodyFromFile"));
    }

    #[test]
    fn method_override_header() {
        assert_eq!(code(&["api", "repos/o/r", "-H", "X-HTTP-Method-Override: DELETE"]), Some("apiMethodOverride"));
    }

    #[test]
    fn two_endpoints() {
        assert_eq!(code(&["api", "a", "b"]), Some("apiTwoEndpoints"));
    }

    #[test]
    fn no_endpoint() {
        assert_eq!(code(&["api"]), Some("apiNoEndpoint"));
    }

    #[test]
    fn graphql_mutation() {
        assert_eq!(code(&["api", "graphql", "-f", "query=mutation{x}"]), Some("graphqlMutation"));
    }

    #[test]
    fn graphql_method() {
        assert_eq!(
            cause(&["api", "graphql", "-X", "GET", "-f", "query={ viewer { login } }"]),
            Some(ApiCause::GraphqlMethod("GET".into()))
        );
    }

    #[test]
    fn graphql_without_query() {
        assert_eq!(code(&["api", "graphql"]), Some("graphqlNoQuery"));
    }

    #[test]
    fn rest_method() {
        assert_eq!(
            cause(&["api", "-X", "DELETE", "repos/o/r/issues/comments/5"]),
            Some(ApiCause::RestMethod("DELETE".into()))
        );
    }

    #[test]
    fn no_api_group_is_the_backdoor() {
        assert_eq!(code(&["graphql", "-f", "query=x"]), Some("apiBackdoor"));
    }

    #[test]
    fn unknown_flag_wins_over_a_mutation_later_in_the_order() {
        assert_eq!(code(&["api", "graphql", "-f", "query=mutation{x}", "-c"]), Some("apiUnknownFlag"));
    }

    #[test]
    fn reported_graphql_read_names_the_unknown_flag_in_english() {
        let argv: Vec<String> = [
            "api",
            "graphql",
            "-f",
            "query=query{repository(owner:\"o\",name:\"r\"){issue(number:1078){title}}}",
            "--jq",
            ".data",
            "-c",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        assert_eq!(first_cause(&argv), Some(ApiCause::UnknownFlag("-c".into())));
        assert!(ask_reason(&argv).contains("`-c`"), "{}", ask_reason(&argv));
        assert!(ask_reason(&argv).ends_with(" — needs confirmation"));
    }

    #[test]
    fn a_read_has_no_cause() {
        let argv: Vec<String> = ["api", "repos/o/r", "--jq", ".id"].iter().map(|s| s.to_string()).collect();
        assert!(is_read(&argv));
        assert_eq!(first_cause(&argv), None);
    }

    fn host(parts: &[&str]) -> Result<Option<String>, String> {
        named_host(&parts.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn named_host_reads_hostname_and_url() {
        let some = |h: &str| Ok(Some(h.to_string()));
        assert_eq!(host(&["api", "repos/o/r"]), Ok(None));
        assert_eq!(host(&["pr", "list", "--hostname", "evil.tld"]), Ok(None));
        assert_eq!(host(&["api", "--hostname", "a.io", "user"]), some("a.io"));
        assert_eq!(host(&["api", "--hostname=A.io:8443", "user"]), some("a.io"));
        assert_eq!(host(&["api", "--hostname", "a.io.", "user"]), some("a.io"));
        assert_eq!(host(&["api", "HTTPS://A.io:443/x?y#z"]), some("a.io"));
        assert_eq!(host(&["api", "//a.io/x"]), some("a.io"));
        assert_eq!(host(&["api", "--hostname", "a.io", "https://a.io/x"]), some("a.io"));
        assert_eq!(host(&["api", "search?q=https://b.io"]), Ok(None));
        assert_eq!(host(&["api", "repos/o/r", "-f", "u=https://b.io", "-H", "https://c.io"]), Ok(None));
    }

    #[test]
    fn named_host_refuses_what_it_cannot_check() {
        for parts in [
            &["api", "--hostname", "", "user"][..],
            &["api", "--hostname", "u@a.io", "user"],
            &["api", "https://u@a.io/x"],
            &["api", "--hostname", "[::1]", "user"],
            &["api", "https://[::1]:8443/x"],
            &["api", "--hostname", "a.io?.b.io", "user"],
            &["api", "--hostname", "a.io:", "user"],
            &["api", "https:///x"],
        ] {
            assert_eq!(host(parts), Err(HOST_UNREADABLE.to_string()), "{parts:?}");
        }
        assert_eq!(host(&["api", "--hostname", "a.io", "https://b.io/x"]), Err(TWO_HOSTS.to_string()));
    }

    fn decide(tool: &str, parts: &[&str]) -> PolicyDecision {
        evaluate_policy(tool, &parts.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn gh_api_to_another_host_is_denied() {
        for parts in [
            &["api", "--hostname", "evil.tld", "user"][..],
            &["api", "--hostname=evil.tld", "user"],
            &["api", "https://evil.tld/user"],
            &["api", "//evil.tld/x"],
            &["api", "--hostname", "github.com@evil.tld", "user"],
            &["api", "--hostname", "evil.tld?.github.com", "user"],
        ] {
            assert!(matches!(decide("gh", parts), PolicyDecision::Deny { .. }), "{parts:?}");
        }
        let PolicyDecision::Deny { reason } = decide("gh", &["api", "--hostname", "evil.tld", "user"]) else { unreachable!() };
        assert!(reason.contains("evil.tld"), "{reason}");
    }

    #[test]
    fn gh_api_to_github_still_reads() {
        for parts in [
            &["api", "--hostname", "github.com", "user"][..],
            &["api", "--hostname=api.github.com", "user"],
            &["api", "https://api.github.com/user"],
            &["api", "search/issues?q=https://x.io"],
        ] {
            assert_eq!(decide("gh", parts), PolicyDecision::Allow, "{parts:?}");
        }
    }

    #[test]
    fn api_naming_two_hosts_is_denied() {
        for parts in [
            &["api", "--hostname", "a.io", "https://b.io/x"][..],
            &["api", "--hostname", "a.io", "--hostname", "b.io", "projects"],
        ] {
            assert!(matches!(decide("glab", parts), PolicyDecision::Deny { .. }), "{parts:?}");
        }
    }

    #[test]
    fn a_url_in_a_field_is_not_an_endpoint() {
        assert!(matches!(
            decide("gh", &["api", "repos/o/r/issues", "-f", "body=https://evil.tld"]),
            PolicyDecision::Ask { .. }
        ));
        assert!(matches!(decide("gh", &["api", "repos/o/r/issues", "-f", "https://evil.tld"]), PolicyDecision::Ask { .. }));
    }

    #[test]
    fn named_host_reads_a_leading_hostname_a_padded_url_and_a_host_header() {
        let some = |h: &str| Ok(Some(h.to_string()));
        assert_eq!(host(&["--hostname", "a.io", "api", "user"]), some("a.io"));
        assert_eq!(host(&["--hostname=A.io", "api", "user"]), some("a.io"));
        assert_eq!(host(&["api", " https://a.io/x"]), some("a.io"));
        assert_eq!(host(&["api", "-H", "Host: a.io:8443", "user"]), some("a.io"));
        assert_eq!(host(&["api", "--header=HOST:a.io", "user"]), some("a.io"));
        assert_eq!(host(&["api", "-H", "X-Host: b.io", "user"]), Ok(None));
        assert_eq!(host(&["--hostname=a.io", "api", "https://b.io/x"]), Err(TWO_HOSTS.to_string()));
        assert_eq!(host(&["api", "-H", "Host: u@b.io", "user"]), Err(HOST_UNREADABLE.to_string()));
    }

    // A `--hostname` before `api` is denied for both tools, even github.com:
    // the space spelling makes the policy read the host as the group.
    #[test]
    fn hostname_before_api_is_denied() {
        for tool in ["gh", "glab"] {
            for parts in [
                &["--hostname=evil.tld", "api", "user"][..],
                &["--hostname", "evil.tld", "api", "user"],
                &["--hostname=github.com", "api", "user"],
                &["--hostname", "git.corp.io", "api", "projects"],
            ] {
                assert!(matches!(decide(tool, parts), PolicyDecision::Deny { .. }), "{tool} {parts:?}");
            }
        }
    }

    #[test]
    fn gh_api_padded_url_or_host_header_to_another_host_is_denied() {
        for parts in [
            &["api", " https://evil.tld/user"][..],
            &["api", "-H", "Host: evil.tld", "user"],
            &["api", "--header=host:evil.tld", "user"],
        ] {
            assert!(matches!(decide("gh", parts), PolicyDecision::Deny { .. }), "{parts:?}");
        }
        assert_eq!(decide("gh", &["api", "-H", "host: github.com", "user"]), PolicyDecision::Allow);
    }
}
