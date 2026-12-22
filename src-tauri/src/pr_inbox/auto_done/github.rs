//! What GitHub says about the PRs auto-Done needs: one GraphQL call per
//! account per [`CHUNK`] questions, each question an alias (`a0`, `a1`, …).
//! Repository names, numbers and branch names travel as variables only, never
//! in the query text. An alias GitHub could not answer (unknown PR, no access)
//! and every question of a failed call stay unanswered.

use super::decide::{parse_time, BranchPr, PrFacts, PrState};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;

/// Questions per call: a small query, far below GitHub's node limit.
pub(crate) const CHUNK: usize = 50;
const PR_FIELDS: &str = "number url state createdAt mergedAt closedAt";
/// PRs read per branch, newest first.
const BRANCH_PRS: usize = 5;

/// One question: a known PR, or the PRs whose head is a branch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Ask {
    Pr { repo: String, number: i64 },
    Branch { repo: String, branch: String },
}

impl Ask {
    pub(crate) fn repo(&self) -> &str {
        match self {
            Ask::Pr { repo, .. } | Ask::Branch { repo, .. } => repo,
        }
    }

    /// `owner/repo#7` or `owner/repo@branch`, for logs.
    pub(crate) fn label(&self) -> String {
        match self {
            Ask::Pr { repo, number } => format!("{repo}#{number}"),
            Ask::Branch { repo, branch } => format!("{repo}@{branch}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Answer {
    Pr(PrFacts),
    Branch { default_branch: Option<String>, nodes: Vec<BranchPr> },
}

/// The GraphQL payload (`query` + `variables`) for `asks`, alias `a{i}` per question.
pub(crate) fn build_query(asks: &[Ask]) -> Value {
    let mut params = Vec::new();
    let mut fields = String::new();
    let mut vars = Map::new();
    for (i, ask) in asks.iter().enumerate() {
        let (owner, name) = ask.repo().split_once('/').unwrap_or(("", ask.repo()));
        vars.insert(format!("o{i}"), json!(owner));
        vars.insert(format!("r{i}"), json!(name));
        params.push(format!("$o{i}:String!,$r{i}:String!"));
        let inner = match ask {
            Ask::Pr { number, .. } => {
                vars.insert(format!("n{i}"), json!(number));
                params.push(format!("$n{i}:Int!"));
                format!("pullRequest(number:$n{i}){{ {PR_FIELDS} }}")
            }
            Ask::Branch { branch, .. } => {
                vars.insert(format!("h{i}"), json!(branch));
                params.push(format!("$h{i}:String!"));
                format!(
                    "defaultBranchRef{{ name }} pullRequests(headRefName:$h{i}, first:{BRANCH_PRS}, \
                     orderBy:{{field:CREATED_AT, direction:DESC}}){{ nodes{{ {PR_FIELDS} headRepository{{ nameWithOwner }} }} }}"
                )
            }
        };
        fields.push_str(&format!(" a{i}: repository(owner:$o{i}, name:$r{i}){{ {inner} }}"));
    }
    json!({ "query": format!("query({}){{{fields} }}", params.join(",")), "variables": vars })
}

fn parse_pr(node: &Value) -> Option<PrFacts> {
    let state = match node.get("state")?.as_str()? {
        "OPEN" => PrState::Open,
        "CLOSED" => PrState::Closed,
        "MERGED" => PrState::Merged,
        _ => return None,
    };
    let ended_at = ["mergedAt", "closedAt"].iter().find_map(|k| node.get(*k).and_then(Value::as_str)).and_then(parse_time);
    Some(PrFacts {
        number: node.get("number")?.as_i64()?,
        url: node.get("url")?.as_str()?.to_string(),
        state,
        created_at: parse_time(node.get("createdAt")?.as_str()?)?,
        ended_at,
    })
}

fn errors(resp: &Value) -> &[Value] {
    resp.get("errors").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// The answer to each of `asks` (same order), None when GitHub gave none: a
/// `null` alias, an error naming the alias, or an error about the whole call.
pub(crate) fn parse_answer(resp: &Value, asks: &[Ask]) -> Vec<Option<Answer>> {
    let errors = errors(resp);
    let failed: BTreeSet<&str> = errors.iter().filter_map(|e| e.pointer("/path/0").and_then(Value::as_str)).collect();
    let whole_call_failed = errors.iter().any(|e| e.pointer("/path/0").is_none());
    asks.iter()
        .enumerate()
        .map(|(i, ask)| {
            let alias = format!("a{i}");
            if whole_call_failed || failed.contains(alias.as_str()) {
                return None;
            }
            let node = resp.get("data")?.get(&alias).filter(|v| v.is_object())?;
            match ask {
                Ask::Pr { .. } => node.get("pullRequest").and_then(parse_pr).map(Answer::Pr),
                Ask::Branch { .. } => {
                    let default_branch = node.pointer("/defaultBranchRef/name").and_then(Value::as_str).map(str::to_string);
                    let nodes = node.pointer("/pullRequests/nodes")?.as_array()?;
                    let nodes = nodes
                        .iter()
                        .filter_map(|n| {
                            let head_repo = n.pointer("/headRepository/nameWithOwner").and_then(Value::as_str);
                            Some(BranchPr { facts: parse_pr(n)?, head_repo: head_repo.map(str::to_string) })
                        })
                        .collect();
                    Some(Answer::Branch { default_branch, nodes })
                }
            }
        })
        .collect()
}

/// Ask every account its questions (`ask(account_id, payload)` = one GraphQL
/// call). A failed call is logged (no token: the text is redacted) and leaves
/// its questions unanswered; the other calls go on.
pub(crate) async fn ask_all<A, Fut>(ask: &A, by_account: BTreeMap<String, BTreeSet<Ask>>) -> HashMap<Ask, Answer>
where
    A: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    let mut out = HashMap::new();
    for (account, asks) in by_account {
        let asks: Vec<Ask> = asks.into_iter().collect();
        for chunk in asks.chunks(CHUNK) {
            let repos = chunk.iter().map(Ask::repo).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>().join(",");
            let resp = match ask(account.clone(), build_query(chunk)).await {
                Ok(resp) => resp,
                Err(error) => {
                    let error = crate::runs::transcript::redact(&error);
                    tracing::warn!(event = "auto_done_github_failed", account_id = %account, %repos, %error);
                    continue;
                }
            };
            for e in errors(&resp) {
                let message = crate::runs::transcript::redact(e.get("message").and_then(Value::as_str).unwrap_or(""));
                let alias = e.pointer("/path/0").and_then(Value::as_str).unwrap_or("");
                let repo = alias.strip_prefix('a').and_then(|i| i.parse::<usize>().ok()).and_then(|i| chunk.get(i)).map(Ask::repo);
                tracing::info!(event = "auto_done_github_item_failed", account_id = %account, repo = %repo.unwrap_or(repos.as_str()), %message);
            }
            for (q, answer) in chunk.iter().zip(parse_answer(&resp, chunk)) {
                if let Some(answer) = answer {
                    out.insert(q.clone(), answer);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr_ask(number: i64) -> Ask {
        Ask::Pr { repo: "octo/shop".into(), number }
    }

    fn node(number: i64, state: &str) -> Value {
        json!({ "number": number, "url": format!("https://github.com/octo/shop/pull/{number}"), "state": state,
                "createdAt": "2026-06-04T00:00:00Z", "mergedAt": null, "closedAt": null })
    }

    #[test]
    fn names_go_in_variables_never_in_the_query_text() {
        let evil = r#"a"){x} b: viewer{login}"#;
        let asks = [pr_ask(7), Ask::Branch { repo: "octo/shop".into(), branch: evil.into() }];
        let payload = build_query(&asks);
        let query = payload["query"].as_str().unwrap();
        assert!(!query.contains(evil) && !query.contains("octo") && !query.contains("shop"), "{query}");
        assert!(query.contains("a0: repository(owner:$o0, name:$r0){ pullRequest(number:$n0)"), "{query}");
        assert!(query.contains("pullRequests(headRefName:$h1"), "{query}");
        assert!(query.starts_with("query($o0:String!,$r0:String!,$n0:Int!,$o1:String!,$r1:String!,$h1:String!){"));
        let vars = &payload["variables"];
        assert_eq!((vars["o0"].as_str(), vars["r0"].as_str(), vars["n0"].as_i64()), (Some("octo"), Some("shop"), Some(7)));
        assert_eq!(vars["h1"].as_str(), Some(evil));
        // Braces balance: the text is one well-formed query.
        assert_eq!(query.matches('{').count(), query.matches('}').count());
    }

    #[test]
    fn parses_merged_closed_and_open_prs_and_branch_lists() {
        let asks = [pr_ask(1), pr_ask(2), pr_ask(3), Ask::Branch { repo: "octo/shop".into(), branch: "b".into() }];
        let mut merged = node(1, "MERGED");
        merged["mergedAt"] = json!("2026-06-05T00:00:00Z");
        let mut branch_pr = node(4, "OPEN");
        branch_pr["headRepository"] = json!({ "nameWithOwner": "octo/shop" });
        let resp = json!({ "data": {
            "a0": { "pullRequest": merged }, "a1": { "pullRequest": node(2, "CLOSED") }, "a2": { "pullRequest": node(3, "OPEN") },
            "a3": { "defaultBranchRef": { "name": "main" }, "pullRequests": { "nodes": [branch_pr] } },
        }});
        let got = parse_answer(&resp, &asks);
        let state = |a: &Option<Answer>| match a {
            Some(Answer::Pr(f)) => Some(f.state),
            _ => None,
        };
        assert_eq!(got.iter().take(3).map(state).collect::<Vec<_>>(), [Some(PrState::Merged), Some(PrState::Closed), Some(PrState::Open)]);
        let Some(Answer::Pr(first)) = &got[0] else { panic!() };
        assert_eq!(first.ended_at, parse_time("2026-06-05T00:00:00Z"));
        let Some(Answer::Branch { default_branch, nodes }) = &got[3] else { panic!("{:?}", got[3]) };
        assert_eq!(default_branch.as_deref(), Some("main"));
        assert_eq!((nodes.len(), nodes[0].head_repo.as_deref(), nodes[0].facts.number), (1, Some("octo/shop"), 4));
    }

    #[test]
    fn a_null_alias_or_an_error_leaves_that_question_unanswered() {
        let asks = [pr_ask(1), pr_ask(2), pr_ask(3)];
        let resp = json!({
            "data": { "a0": { "pullRequest": node(1, "MERGED") }, "a1": { "pullRequest": null }, "a2": null },
            "errors": [{ "type": "NOT_FOUND", "path": ["a1", "pullRequest"], "message": "Could not resolve" }],
        });
        let got = parse_answer(&resp, &asks);
        assert!(matches!(got[0], Some(Answer::Pr(_))));
        assert!(got[1].is_none() && got[2].is_none());
        // An error about the whole call (rate limit): nothing counts.
        let limited = json!({ "data": { "a0": { "pullRequest": node(1, "MERGED") } },
                              "errors": [{ "type": "RATE_LIMITED", "message": "API rate limit exceeded" }] });
        assert!(parse_answer(&limited, &asks).iter().all(Option::is_none));
        assert!(parse_answer(&json!({ "message": "Bad credentials" }), &asks).iter().all(Option::is_none));
    }

    #[tokio::test]
    async fn a_failed_call_skips_only_its_account_and_chunks_cap_each_call() {
        let calls = std::sync::Mutex::new(Vec::new());
        let ask = |account: String, payload: Value| {
            let n = payload["variables"].as_object().unwrap().keys().filter(|k| k.starts_with('n')).count();
            calls.lock().unwrap().push((account.clone(), n));
            let data: Map<String, Value> = (0..n).map(|i| (format!("a{i}"), json!({ "pullRequest": node(i as i64, "MERGED") }))).collect();
            std::future::ready(if account == "bad" { Err("HTTP 401 Bad credentials".to_string()) } else { Ok(json!({ "data": data })) })
        };
        let mut by_account = BTreeMap::new();
        by_account.insert("bad".to_string(), BTreeSet::from([pr_ask(1)]));
        by_account.insert("good".to_string(), (0..(CHUNK as i64 + 1)).map(|n| Ask::Pr { repo: "o/r".into(), number: n }).collect());
        let got = ask_all(&ask, by_account).await;
        assert!(!got.contains_key(&pr_ask(1)));
        assert_eq!(got.len(), CHUNK + 1);
        assert_eq!(*calls.lock().unwrap(), [("bad".to_string(), 1), ("good".to_string(), CHUNK), ("good".to_string(), 1)]);
    }
}
