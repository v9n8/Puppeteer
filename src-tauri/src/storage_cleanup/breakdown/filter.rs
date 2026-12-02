//! The Storage tab's filter: engine, project and a time window. The frontend
//! turns the chosen age bucket into RFC 3339 bounds; this side only applies
//! them as `[from, to)`, so two buckets that share a bound never overlap.

use chrono::{DateTime, Utc};
use serde::Deserialize;
use std::time::SystemTime;

pub const ENGINE_CLAUDE: &str = "claude";
pub const ENGINE_CODEX: &str = "codex";

/// What the frontend sends. Every field is optional; blank counts as unset.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct StorageFilter {
    /// `claude` | `codex`.
    pub engine: Option<String>,
    pub project_id: Option<String>,
    /// RFC 3339, inclusive.
    pub from: Option<String>,
    /// RFC 3339, exclusive.
    pub to: Option<String>,
}

/// `[from, to)`; a missing bound is open.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Window {
    pub from: Option<DateTime<Utc>>,
    pub to: Option<DateTime<Utc>>,
}

impl Window {
    /// Everything last changed before `cutoff`: the auto-clean's "older than N days".
    pub fn before(cutoff: DateTime<Utc>) -> Self {
        Self { from: None, to: Some(cutoff) }
    }

    pub fn contains(&self, at: DateTime<Utc>) -> bool {
        self.from.is_none_or(|from| at >= from) && self.to.is_none_or(|to| at < to)
    }

    pub fn contains_time(&self, at: SystemTime) -> bool {
        self.contains(at.into())
    }

    /// A stamp as stored in the database. One that is missing or does not
    /// parse has no age: only a window with no bound holds it.
    pub fn contains_stamp(&self, stamp: Option<&str>) -> bool {
        match stamp.and_then(|s| DateTime::parse_from_rfc3339(s).ok()) {
            Some(at) => self.contains(at.with_timezone(&Utc)),
            None => self.from.is_none() && self.to.is_none(),
        }
    }
}

/// A parsed [`StorageFilter`].
#[derive(Debug, Clone, Default)]
pub struct Scope {
    pub engine: Option<String>,
    pub project_id: Option<String>,
    pub window: Window,
}

impl Scope {
    /// Every engine and project, within `window`.
    pub fn everything(window: Window) -> Self {
        Self { window, ..Default::default() }
    }

    pub fn parse(filter: &StorageFilter) -> Result<Self, String> {
        let engine = given(&filter.engine);
        if let Some(engine) = &engine {
            if engine != ENGINE_CLAUDE && engine != ENGINE_CODEX {
                return Err(format!("unknown engine: {engine}"));
            }
        }
        let window = Window { from: bound("from", &filter.from)?, to: bound("to", &filter.to)? };
        if let (Some(from), Some(to)) = (window.from, window.to) {
            if from > to {
                return Err("from is after to".into());
            }
        }
        Ok(Self { engine, project_id: given(&filter.project_id), window })
    }

    pub fn wants_engine(&self, engine: &str) -> bool {
        self.engine.as_deref().is_none_or(|e| e == engine)
    }

    pub fn wants_project(&self, project_id: &str) -> bool {
        self.project_id.as_deref().is_none_or(|p| p == project_id)
    }
}

fn given(value: &Option<String>) -> Option<String> {
    value.as_deref().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string)
}

fn bound(name: &str, value: &Option<String>) -> Result<Option<DateTime<Utc>>, String> {
    given(value)
        .map(|v| DateTime::parse_from_rfc3339(&v).map(|at| at.with_timezone(&Utc)).map_err(|e| format!("{name}: {e}")))
        .transpose()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc)
    }

    fn filter(from: Option<&str>, to: Option<&str>) -> StorageFilter {
        StorageFilter { from: from.map(Into::into), to: to.map(Into::into), ..Default::default() }
    }

    /// A "7–15 days" bucket: 15 days ago is in, 7 days ago is the next bucket's.
    #[test]
    fn a_window_takes_its_start_and_leaves_out_its_end() {
        let window = Scope::parse(&filter(Some("2026-11-17T00:00:00+07:00"), Some("2026-11-25T00:00:00+07:00"))).unwrap().window;
        assert!(window.contains(at("2026-11-17T00:00:00+07:00")));
        assert!(window.contains(at("2026-11-16T17:00:00Z")), "the same instant in UTC");
        assert!(!window.contains(at("2026-11-16T16:59:59.999Z")));
        assert!(window.contains(at("2026-11-24T16:59:59.999Z")));
        assert!(!window.contains(at("2026-11-25T00:00:00+07:00")));
    }

    #[test]
    fn an_open_bound_takes_everything_on_its_side() {
        let over_30 = Window::before(at("2026-11-02T00:00:00Z"));
        assert!(over_30.contains(at("2000-01-01T00:00:00Z")));
        assert!(!over_30.contains(at("2026-11-02T00:00:00Z")));
        let within_7 = Scope::parse(&filter(Some("2026-11-25T00:00:00Z"), None)).unwrap().window;
        assert!(within_7.contains(at("2099-01-01T00:00:00Z")), "a clock set back");
        assert!(Window::default().contains(at("1970-01-01T00:00:00Z")));
    }

    #[test]
    fn a_stamp_that_does_not_parse_is_only_in_the_unbounded_window() {
        let bounded = Window::before(at("2026-11-02T00:00:00Z"));
        assert!(bounded.contains_stamp(Some("2026-10-01T00:00:00+00:00")));
        assert!(!bounded.contains_stamp(Some("c")));
        assert!(!bounded.contains_stamp(None));
        assert!(Window::default().contains_stamp(Some("c")));
        assert!(Window::default().contains_stamp(None));
    }

    #[test]
    fn a_file_time_is_checked_like_a_stamp() {
        let window = Window::before(at("2026-11-02T00:00:00Z"));
        let inside = SystemTime::from(at("2026-11-01T23:59:59Z"));
        assert!(window.contains_time(inside));
        assert!(!window.contains_time(SystemTime::from(at("2026-11-02T00:00:00Z"))));
    }

    #[test]
    fn a_blank_filter_is_everything_and_a_bad_one_is_refused() {
        let blank = StorageFilter { engine: Some(" ".into()), project_id: Some(String::new()), from: Some(String::new()), to: None };
        let scope = Scope::parse(&blank).unwrap();
        assert_eq!((scope.engine, scope.project_id, scope.window), (None, None, Window::default()));
        assert!(Scope::parse(&StorageFilter { engine: Some("gemini".into()), ..Default::default() }).is_err());
        assert!(Scope::parse(&filter(Some("yesterday"), None)).is_err());
        assert!(Scope::parse(&filter(Some("2026-11-02T00:00:00Z"), Some("2026-11-01T00:00:00Z"))).is_err());
        assert!(Scope::parse(&filter(Some("2026-11-01T00:00:00Z"), Some("2026-11-01T00:00:00Z"))).is_ok(), "an empty window");
    }

    #[test]
    fn a_scope_matches_its_engine_and_project_only() {
        let scope = Scope::parse(&StorageFilter { engine: Some("codex".into()), project_id: Some("p1".into()), ..Default::default() }).unwrap();
        assert!(scope.wants_engine("codex") && !scope.wants_engine("claude"));
        assert!(scope.wants_project("p1") && !scope.wants_project("p2"));
        let all = Scope::everything(Window::default());
        assert!(all.wants_engine("claude") && all.wants_project("anything"));
    }
}
