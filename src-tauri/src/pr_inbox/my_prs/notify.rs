//! The one notification a poller round shows for new reviews and comments on
//! the user's PRs, in the app's language (`vi`, else English). Built here
//! because the poller has no webview; same layout as the review list's.

use super::seen::NewEvent;
use super::types::EventKind;

/// Events listed by name; the rest are counted.
const SHOWN: usize = 3;

fn line(event: &NewEvent, vi: bool) -> String {
    // `owner/repo`: repo names collide across orgs.
    let pr = format!("{}/{}#{}", event.owner, event.repo, event.number);
    let who = &event.who;
    match (event.kind, vi) {
        (EventKind::Approved, false) => format!("{who} approved {pr}"),
        (EventKind::ChangesRequested, false) => format!("{who} requested changes on {pr}"),
        (EventKind::Commented, false) => format!("{who} commented on {pr}"),
        (EventKind::Approved, true) => format!("{who} đã approve {pr}"),
        (EventKind::ChangesRequested, true) => format!("{who} yêu cầu sửa {pr}"),
        (EventKind::Commented, true) => format!("{who} comment trên {pr}"),
    }
}

/// Title and body for `new`; None when there is nothing to say. The title is
/// always the count, so it never reads like a review-request notification.
pub(super) fn compose(new: &[NewEvent], lang: &str) -> Option<(String, String)> {
    if new.is_empty() {
        return None;
    }
    let vi = lang == "vi";
    let count = new.len();
    let title = match (vi, count) {
        (true, _) => format!("{count} cập nhật mới trên PR của bạn"),
        (false, 1) => "1 new update on your PRs".to_string(),
        (false, _) => format!("{count} new updates on your PRs"),
    };
    let mut lines: Vec<String> = new.iter().take(SHOWN).map(|e| line(e, vi)).collect();
    if count > SHOWN {
        let more = count - SHOWN;
        lines.push(if vi { format!("và {more} cập nhật khác") } else { format!("and {more} more") });
    }
    Some((title, lines.join("\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(kind: EventKind, who: &str, number: u64) -> NewEvent {
        NewEvent { kind, who: who.into(), owner: "acme".into(), repo: "web".into(), number }
    }

    #[test]
    fn one_event_names_who_what_and_the_pr() {
        let cases = [
            (EventKind::Approved, "alice approved acme/web#7", "alice đã approve acme/web#7"),
            (EventKind::ChangesRequested, "alice requested changes on acme/web#7", "alice yêu cầu sửa acme/web#7"),
            (EventKind::Commented, "alice commented on acme/web#7", "alice comment trên acme/web#7"),
        ];
        for (kind, en, vi) in cases {
            let new = [ev(kind, "alice", 7)];
            assert_eq!(compose(&new, "en"), Some(("1 new update on your PRs".into(), en.into())));
            assert_eq!(compose(&new, "vi"), Some(("1 cập nhật mới trên PR của bạn".into(), vi.into())));
        }
    }

    #[test]
    fn three_events_make_one_grouped_notification() {
        let new = [
            ev(EventKind::Approved, "alice", 1),
            ev(EventKind::ChangesRequested, "bob", 2),
            ev(EventKind::Commented, "carol", 1),
        ];
        assert_eq!(
            compose(&new, "en"),
            Some((
                "3 new updates on your PRs".into(),
                "alice approved acme/web#1\nbob requested changes on acme/web#2\ncarol commented on acme/web#1".into()
            ))
        );
    }

    #[test]
    fn five_events_list_three_and_n_more() {
        let new: Vec<NewEvent> = (1..=5).map(|n| ev(EventKind::Commented, "alice", n)).collect();
        let (title, body) = compose(&new, "en").unwrap();
        assert_eq!(title, "5 new updates on your PRs");
        assert_eq!(
            body,
            "alice commented on acme/web#1\nalice commented on acme/web#2\nalice commented on acme/web#3\nand 2 more"
        );
        let (title, body) = compose(&new, "vi").unwrap();
        assert_eq!(title, "5 cập nhật mới trên PR của bạn");
        assert!(body.ends_with("\nalice comment trên acme/web#3\nvà 2 cập nhật khác"), "{body}");
    }

    #[test]
    fn the_title_is_singular_for_one_update() {
        assert_eq!(compose(&[ev(EventKind::Approved, "a", 1)], "en").unwrap().0, "1 new update on your PRs");
        let two = [ev(EventKind::Approved, "a", 1), ev(EventKind::Approved, "b", 1)];
        assert_eq!(compose(&two, "en").unwrap().0, "2 new updates on your PRs");
        assert_eq!(compose(&[], "en"), None);
    }

    #[test]
    fn anything_but_vi_is_english() {
        let new = [ev(EventKind::Approved, "alice", 7)];
        for lang in ["en", "fr", "", "VI"] {
            assert_eq!(compose(&new, lang).unwrap().1, "alice approved acme/web#7", "{lang}");
        }
    }
}
