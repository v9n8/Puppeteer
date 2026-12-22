//! Which GitHub account asks about a PR. A session's PR may be made with any of
//! its project's enabled accounts (the commit dialog lets the user pick), and a
//! private repo may be readable by only one of them, so each question is asked
//! with the run's own account, then the project default, then the project's
//! other enabled GitHub accounts, until one gets an answer.

use super::github::{self, Answer, Ask};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::future::Future;

/// The accounts to try, in order, without repeats.
pub(crate) fn account_order(pinned: Option<&str>, default: Option<&str>, enabled: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    merge(&mut out, pinned.into_iter().chain(default).chain(enabled.iter().map(String::as_str)));
    out
}

/// Append the accounts of `more` that `order` lacks (two runs of one PR may differ).
pub(crate) fn merge<'a>(order: &mut Vec<String>, more: impl IntoIterator<Item = &'a str>) {
    for id in more {
        if !id.is_empty() && !order.iter().any(|o| o == id) {
            order.push(id.to_string());
        }
    }
}

/// The next call per account: each unanswered question with the next account
/// of its list (`tried` counts the accounts used so far). Empty when done.
pub(crate) fn next_calls(
    questions: &BTreeMap<Ask, Vec<String>>,
    answers: &HashMap<Ask, Answer>,
    tried: &mut HashMap<Ask, usize>,
) -> BTreeMap<String, BTreeSet<Ask>> {
    let mut calls: BTreeMap<String, BTreeSet<Ask>> = BTreeMap::new();
    for (question, accounts) in questions {
        if answers.contains_key(question) {
            continue;
        }
        let used = tried.entry(question.clone()).or_insert(0);
        if let Some(account) = accounts.get(*used) {
            *used += 1;
            calls.entry(account.clone()).or_default().insert(question.clone());
        }
    }
    calls
}

/// The questions every account was asked about and none answered. None after
/// a time-out: an account counts as tried when its call starts, so the call
/// cut off may be the one that would have answered (the next round tells).
pub(crate) fn unseen<'a>(
    questions: &'a BTreeMap<Ask, Vec<String>>,
    answers: &HashMap<Ask, Answer>,
    tried: &HashMap<Ask, usize>,
    timed_out: bool,
) -> Vec<&'a Ask> {
    if timed_out {
        return Vec::new();
    }
    questions
        .iter()
        .filter(|(q, accounts)| !answers.contains_key(*q) && tried.get(*q).copied().unwrap_or(0) >= accounts.len())
        .map(|(q, _)| q)
        .collect()
}

/// Ask until every question has an answer or ran out of accounts. `answers`
/// fills as calls return, so a time-out keeps what already came back.
pub(crate) async fn ask_with_fallback<A, Fut>(
    ask: &A,
    questions: &BTreeMap<Ask, Vec<String>>,
    answers: &mut HashMap<Ask, Answer>,
    tried: &mut HashMap<Ask, usize>,
) where
    A: Fn(String, Value) -> Fut,
    Fut: Future<Output = Result<Value, String>>,
{
    loop {
        let calls = next_calls(questions, answers, tried);
        if calls.is_empty() {
            return;
        }
        answers.extend(github::ask_all(ask, calls).await);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| x.to_string()).collect()
    }

    #[test]
    fn the_runs_account_then_the_default_then_the_other_enabled_ones() {
        assert_eq!(account_order(Some("rev"), Some("def"), &s(&["a", "def", "rev", "b"])), ["rev", "def", "a", "b"]);
        assert_eq!(account_order(None, Some("def"), &s(&["a"])), ["def", "a"]);
        assert_eq!(account_order(None, None, &s(&["a", ""])), ["a"]);
        assert!(account_order(None, None, &[]).is_empty());
        let mut order = s(&["def"]);
        merge(&mut order, ["x", "def"]);
        assert_eq!(order, ["def", "x"]);
    }

    #[test]
    fn an_unanswered_question_moves_to_its_next_account_until_none_is_left() {
        let pr = Ask::Pr { repo: "o/r".into(), number: 1 };
        let other = Ask::Pr { repo: "o/r".into(), number: 2 };
        let questions = BTreeMap::from([(pr.clone(), s(&["def", "b"])), (other.clone(), s(&["def"]))]);
        let mut tried = HashMap::new();
        let mut answers = HashMap::new();
        let first = next_calls(&questions, &answers, &mut tried);
        assert_eq!(first, BTreeMap::from([("def".to_string(), BTreeSet::from([pr.clone(), other.clone()]))]));
        // `other` answered by the default; `pr` was not: it goes to `b` alone.
        let facts = super::super::decide::PrFacts {
            number: 2,
            url: String::new(),
            state: super::super::decide::PrState::Merged,
            created_at: chrono::Utc::now(),
            ended_at: None,
        };
        answers.insert(other, Answer::Pr(facts));
        let second = next_calls(&questions, &answers, &mut tried);
        assert_eq!(second, BTreeMap::from([("b".to_string(), BTreeSet::from([pr.clone()]))]));
        assert!(next_calls(&questions, &answers, &mut tried).is_empty(), "no account left");
        assert_eq!(tried[&pr], 2);
    }

    #[test]
    fn a_question_is_unseen_only_when_every_account_answered_nothing_before_any_time_out() {
        let pr = Ask::Pr { repo: "o/r".into(), number: 1 };
        let half = Ask::Pr { repo: "o/r".into(), number: 2 };
        let questions = BTreeMap::from([(pr.clone(), s(&["a", "b"])), (half.clone(), s(&["a", "b"]))]);
        let answers = HashMap::new();
        let tried = HashMap::from([(pr.clone(), 2), (half, 1)]);
        assert_eq!(unseen(&questions, &answers, &tried, false), [&pr]);
        // The last call of `pr` may be the one the time-out cut: not unseen.
        assert!(unseen(&questions, &answers, &tried, true).is_empty());
    }
}
