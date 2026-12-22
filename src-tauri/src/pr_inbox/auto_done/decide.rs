//! Pure rules of auto-Done: which run gets Done for what GitHub says about its
//! PR, and which PR of a branch belongs to a session.

use super::candidates::Candidate;
use chrono::{DateTime, Duration, Utc};

/// A branch PR opened this long after the session's last activity is not its PR.
pub(crate) const LINK_GRACE_DAYS: i64 = 3;
/// `runs.type` of a PR review (or reading guide) run.
pub(crate) const REVIEW_KIND: &str = "review_pr";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PrState {
    Open,
    Closed,
    Merged,
}

/// What GitHub says about one PR.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrFacts {
    pub number: i64,
    pub url: String,
    pub state: PrState,
    pub created_at: DateTime<Utc>,
    /// When it was merged or closed.
    pub ended_at: Option<DateTime<Utc>>,
}

impl PrFacts {
    /// Merged: GitHub will not change its answer, so it is asked once per app run.
    /// A closed PR can be reopened (and merged later), so it is asked again.
    pub fn is_final(&self) -> bool {
        self.state == PrState::Merged
    }
}

/// A PR found by its head branch, with the repository the branch lives in.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct BranchPr {
    pub facts: PrFacts,
    /// `owner/repo` of the head branch; None when the fork was deleted.
    pub head_repo: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Skip {
    /// No answer from GitHub (error, unknown PR): nothing is tagged on uncertain data.
    Unknown,
    Running,
    AlreadyDone,
    /// Open, or (for a session) closed without a merge.
    NotEnded,
    /// The user changed the flag after the PR was opened: their choice stays.
    UserChanged,
    /// A stored change time that does not parse.
    UnknownTime,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Decision {
    Tag,
    Skip(Skip),
}

pub(crate) fn parse_time(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim()).ok().map(|t| t.with_timezone(&Utc))
}

/// Whether `run` gets the Done flag (`done_id`) for `pr`. A review ends with a
/// merged or closed PR; a session only with a merged one. A run whose flag
/// changed after the PR was opened keeps it; one never changed since the
/// change time was recorded (NULL) is eligible.
pub(crate) fn decide(run: &Candidate, pr: Option<&PrFacts>, done_id: &str) -> Decision {
    let Some(pr) = pr else { return Decision::Skip(Skip::Unknown) };
    if run.status == "running" {
        return Decision::Skip(Skip::Running);
    }
    if run.flag_id.as_deref() == Some(done_id) {
        return Decision::Skip(Skip::AlreadyDone);
    }
    let ended = match pr.state {
        PrState::Merged => true,
        PrState::Closed => run.kind == REVIEW_KIND,
        PrState::Open => false,
    };
    if !ended {
        return Decision::Skip(Skip::NotEnded);
    }
    match run.flag_set_at.as_deref().map(parse_time) {
        None => Decision::Tag,
        Some(None) => Decision::Skip(Skip::UnknownTime),
        Some(Some(at)) if at > pr.created_at => Decision::Skip(Skip::UserChanged),
        Some(Some(_)) => Decision::Tag,
    }
}

/// The session's PR among those of its branch: never on the default branch,
/// only PRs whose head is in the session's repo (not a fork), the newest one
/// opened at most [`LINK_GRACE_DAYS`] after the session's last activity and
/// not ended before the session began — a branch name reused later does not
/// link an old session to a new PR.
pub(crate) fn pick_branch_pr(run: &Candidate, default_branch: Option<&str>, nodes: &[BranchPr]) -> Option<PrFacts> {
    let branch = run.git_branch.as_deref().filter(|b| !b.is_empty())?;
    if default_branch == Some(branch) {
        return None;
    }
    let began = parse_time(&run.created_at)?;
    let latest_open = parse_time(&run.last_activity)? + Duration::days(LINK_GRACE_DAYS);
    let mut own: Vec<&BranchPr> = nodes
        .iter()
        .filter(|n| n.head_repo.as_deref().is_some_and(|h| h.eq_ignore_ascii_case(&run.pr_repo)))
        .collect();
    own.sort_by(|a, b| b.facts.created_at.cmp(&a.facts.created_at));
    own.into_iter()
        .find(|n| n.facts.created_at <= latest_open && n.facts.ended_at.is_none_or(|end| end >= began))
        .map(|n| n.facts.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(raw: &str) -> DateTime<Utc> {
        parse_time(raw).unwrap()
    }

    fn facts(number: i64, state: PrState, created: &str, ended: Option<&str>) -> PrFacts {
        PrFacts {
            number,
            url: format!("https://github.com/o/r/pull/{number}"),
            state,
            created_at: at(created),
            ended_at: ended.map(at),
        }
    }

    fn run(kind: &str) -> Candidate {
        Candidate {
            id: "r1".into(),
            project_id: "p1".into(),
            kind: kind.into(),
            status: "done".into(),
            flag_id: Some("in_review".into()),
            flag_set_at: None,
            pr_repo: "o/r".into(),
            pr_number: Some(7),
            git_branch: Some("feature/x".into()),
            pinned_account: None,
            default_account: Some("acc".into()),
            created_at: "2026-06-01T00:00:00Z".into(),
            last_activity: "2026-06-05T00:00:00Z".into(),
        }
    }

    const OPENED: &str = "2026-06-04T00:00:00Z";

    #[test]
    fn a_review_ends_with_a_merged_or_closed_pr_a_session_only_with_a_merge() {
        let cases = [
            (REVIEW_KIND, PrState::Merged, Decision::Tag),
            (REVIEW_KIND, PrState::Closed, Decision::Tag),
            (REVIEW_KIND, PrState::Open, Decision::Skip(Skip::NotEnded)),
            ("session", PrState::Merged, Decision::Tag),
            ("session", PrState::Closed, Decision::Skip(Skip::NotEnded)),
            ("session", PrState::Open, Decision::Skip(Skip::NotEnded)),
        ];
        for (kind, state, want) in cases {
            assert_eq!(decide(&run(kind), Some(&facts(7, state, OPENED, None)), "done"), want, "{kind} {state:?}");
        }
    }

    #[test]
    fn no_answer_a_running_run_and_a_run_already_done_are_skipped() {
        let merged = facts(7, PrState::Merged, OPENED, None);
        assert_eq!(decide(&run("session"), None, "done"), Decision::Skip(Skip::Unknown));
        let running = Candidate { status: "running".into(), ..run("session") };
        assert_eq!(decide(&running, Some(&merged), "done"), Decision::Skip(Skip::Running));
        let done = Candidate { flag_id: Some("done".into()), ..run("session") };
        assert_eq!(decide(&done, Some(&merged), "done"), Decision::Skip(Skip::AlreadyDone));
        // A renamed Done keeps its id: the id is what counts.
        let no_flag = Candidate { flag_id: None, ..run("session") };
        assert_eq!(decide(&no_flag, Some(&merged), "done"), Decision::Tag);
    }

    #[test]
    fn a_flag_changed_after_the_pr_opened_is_kept() {
        let merged = facts(7, PrState::Merged, OPENED, None);
        let with = |set: Option<&str>| Candidate { flag_set_at: set.map(str::to_string), ..run(REVIEW_KIND) };
        assert_eq!(decide(&with(None), Some(&merged), "done"), Decision::Tag, "unknown time: eligible");
        assert_eq!(decide(&with(Some("2026-06-03T23:59:59Z")), Some(&merged), "done"), Decision::Tag);
        assert_eq!(decide(&with(Some(OPENED)), Some(&merged), "done"), Decision::Tag, "same second");
        assert_eq!(
            decide(&with(Some("2026-06-04T00:00:01Z")), Some(&merged), "done"),
            Decision::Skip(Skip::UserChanged)
        );
        // Compared as times, not strings: +07:00 is earlier than it reads.
        assert_eq!(decide(&with(Some("2026-06-04T06:00:00+07:00")), Some(&merged), "done"), Decision::Tag);
        assert_eq!(decide(&with(Some("yesterday")), Some(&merged), "done"), Decision::Skip(Skip::UnknownTime));
    }

    #[test]
    fn only_a_merge_is_final() {
        assert!(facts(7, PrState::Merged, OPENED, None).is_final());
        assert!(!facts(7, PrState::Closed, OPENED, None).is_final(), "a closed PR can be reopened");
        assert!(!facts(7, PrState::Open, OPENED, None).is_final());
    }

    fn node(number: i64, created: &str, ended: Option<&str>, head: Option<&str>) -> BranchPr {
        BranchPr { facts: facts(number, PrState::Merged, created, ended), head_repo: head.map(str::to_string) }
    }

    #[test]
    fn the_branch_pr_is_the_newest_of_the_sessions_repo_within_its_time() {
        let s = run("session");
        let nodes = [
            node(1, "2026-05-01T00:00:00Z", Some("2026-05-02T00:00:00Z"), Some("o/r")),
            node(2, "2026-06-04T00:00:00Z", None, Some("O/R")),
            node(3, "2026-06-06T00:00:00Z", None, Some("fork/r")),
        ];
        assert_eq!(pick_branch_pr(&s, Some("main"), &nodes).map(|f| f.number), Some(2), "fork and old PR left out");
        assert_eq!(pick_branch_pr(&s, Some("feature/x"), &nodes), None, "the default branch never links");
        let detached = Candidate { git_branch: None, ..run("session") };
        assert_eq!(pick_branch_pr(&detached, Some("main"), &nodes), None);
    }

    #[test]
    fn a_reused_branch_name_does_not_link_an_old_session() {
        let s = run("session");
        // Opened more than three days after the last activity.
        let later = [node(9, "2026-06-08T00:00:01Z", None, Some("o/r"))];
        assert_eq!(pick_branch_pr(&s, Some("main"), &later), None);
        let edge = [node(9, "2026-06-08T00:00:00Z", None, Some("o/r"))];
        assert_eq!(pick_branch_pr(&s, Some("main"), &edge).map(|f| f.number), Some(9));
        // Ended before the session began.
        let before = [node(8, "2026-05-01T00:00:00Z", Some("2026-05-31T23:59:59Z"), Some("o/r"))];
        assert_eq!(pick_branch_pr(&s, Some("main"), &before), None);
        // Unknown head repository (deleted fork): not linked.
        assert_eq!(pick_branch_pr(&s, Some("main"), &[node(5, OPENED, None, None)]), None);
    }
}
