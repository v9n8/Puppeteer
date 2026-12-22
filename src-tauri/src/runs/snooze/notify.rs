//! The one banner a due-check round shows for the sessions that came back from a
//! snooze (TU-11), in the app's language (`en` | `vi`). Built here because the
//! check has no webview.

/// Sessions named in a grouped banner.
const SHOWN: usize = 3;

/// The macOS "Open" button (`runNotify.open` in the UI's dictionaries).
pub(super) fn open_label(lang: &str) -> &'static str {
    if lang == "vi" {
        "Mở"
    } else {
        "Open"
    }
}

fn name(title: Option<&str>, vi: bool) -> String {
    match title.map(str::trim).filter(|t| !t.is_empty()) {
        Some(t) => t.to_string(),
        None if vi => "Session chưa đặt tên".to_string(),
        None => "Untitled session".to_string(),
    }
}

/// Title and body for the sessions back from a snooze, earliest due first;
/// None when there is none.
pub(super) fn compose(titles: &[Option<String>], lang: &str) -> Option<(String, String)> {
    let vi = lang == "vi";
    match titles {
        [] => None,
        [only] => {
            let title = if vi { "Session đã hoãn đã quay lại" } else { "A snoozed session is back" };
            Some((title.to_string(), name(only.as_deref(), vi)))
        }
        many => {
            let count = many.len();
            let title = if vi {
                format!("{count} Session đã hoãn đã quay lại")
            } else {
                format!("{count} snoozed sessions are back")
            };
            let mut body = many.iter().take(SHOWN).map(|t| name(t.as_deref(), vi)).collect::<Vec<_>>().join(", ");
            if count > SHOWN {
                body.push('…');
            }
            Some((title, body))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(names: &[Option<&str>]) -> Vec<Option<String>> {
        names.iter().map(|n| n.map(str::to_string)).collect()
    }

    #[test]
    fn nothing_due_shows_nothing() {
        assert_eq!(compose(&[], "en"), None);
    }

    #[test]
    fn one_session_is_named_in_the_body() {
        assert_eq!(
            compose(&titles(&[Some("Fix login")]), "en"),
            Some(("A snoozed session is back".to_string(), "Fix login".to_string()))
        );
        assert_eq!(
            compose(&titles(&[Some("Fix login")]), "vi"),
            Some(("Session đã hoãn đã quay lại".to_string(), "Fix login".to_string()))
        );
    }

    #[test]
    fn an_untitled_session_gets_a_fallback_name() {
        assert_eq!(compose(&titles(&[None]), "en").unwrap().1, "Untitled session");
        assert_eq!(compose(&titles(&[Some("  ")]), "vi").unwrap().1, "Session chưa đặt tên");
    }

    #[test]
    fn several_sessions_make_one_banner_naming_the_first_three() {
        let two = compose(&titles(&[Some("a"), None]), "en").unwrap();
        assert_eq!(two, ("2 snoozed sessions are back".to_string(), "a, Untitled session".to_string()));
        let four = compose(&titles(&[Some("a"), Some("b"), Some("c"), Some("d")]), "vi").unwrap();
        assert_eq!(four, ("4 Session đã hoãn đã quay lại".to_string(), "a, b, c…".to_string()));
    }

    #[test]
    fn the_open_button_follows_the_language() {
        assert_eq!(open_label("vi"), "Mở");
        assert_eq!(open_label("en"), "Open");
    }
}
