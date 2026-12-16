//! The leave-check stage of an app quit, as a pure state machine.
//!
//! Before the quit policy runs (`procs::quit::request_quit`), every window with
//! unsaved-edit protection is asked whether it may be discarded. The quit goes
//! on once all of them said yes (or were destroyed), and stops at the first no.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

#[derive(Debug, Default)]
pub enum QuitFlow {
    #[default]
    Idle,
    /// Asked at `since`; `waiting` have not answered yet.
    LeaveCheck {
        since: Instant,
        waiting: BTreeSet<String>,
    },
}

/// Result of a new quit request.
#[derive(Debug, PartialEq, Eq)]
pub enum Begin {
    /// A check is already open (a duplicate delivery of the same input): do not
    /// ask again, only raise this window so the open question is seen.
    Ignore(Option<String>),
    /// Ask these windows.
    Ask(Vec<String>),
    /// Nothing to ask: run the quit policy.
    RunPolicy,
}

/// Result of a window's answer (or of its going away).
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// Not part of an open check.
    Ignore,
    /// Others still have to answer.
    Wait,
    /// The window said no: the quit is off.
    Cancelled,
    /// Everyone agreed: run the quit policy.
    RunPolicy,
}

impl QuitFlow {
    /// Start a quit with `guarded` (live windows answering leave checks). An
    /// unanswered check older than `ttl` (its webview reloaded and lost the
    /// question) is dropped and asked again.
    pub fn begin(&mut self, guarded: Vec<String>, now: Instant, ttl: Duration) -> Begin {
        if let Self::LeaveCheck { since, waiting } = self {
            if now.saturating_duration_since(*since) < ttl {
                return Begin::Ignore(waiting.iter().next().cloned());
            }
        }
        if guarded.is_empty() {
            *self = Self::Idle;
            return Begin::RunPolicy;
        }
        *self = Self::LeaveCheck {
            since: now,
            waiting: guarded.iter().cloned().collect(),
        };
        Begin::Ask(guarded)
    }

    /// Window `label` answered `ok`.
    pub fn answer(&mut self, label: &str, ok: bool) -> Answer {
        let Self::LeaveCheck { waiting, .. } = self else {
            return Answer::Ignore;
        };
        if !waiting.remove(label) {
            return Answer::Ignore;
        }
        if !ok {
            *self = Self::Idle;
            return Answer::Cancelled;
        }
        if waiting.is_empty() {
            *self = Self::Idle;
            return Answer::RunPolicy;
        }
        Answer::Wait
    }

    /// Window `label` is gone or stopped guarding: nothing of it is left to
    /// lose, so it counts as a yes.
    pub fn forget(&mut self, label: &str) -> Answer {
        self.answer(label, true)
    }
}
