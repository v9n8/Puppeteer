//! The one notification a poller round shows for its new review requests, in
//! the app's language (`en` | `vi`). Built here because the poller has no webview.

use super::types::PrInboxItem;

/// PRs listed by name in a grouped notification.
const SHOWN: usize = 3;

fn line(item: &PrInboxItem) -> String {
    // `owner/repo`: repo names collide across orgs.
    format!("{}/{}#{} {}", item.owner, item.repo, item.number, item.title)
}

/// The macOS "Open" button (`runNotify.open` in the UI's dictionaries).
pub(super) fn open_label(lang: &str) -> &'static str {
    if lang == "vi" {
        "Mở"
    } else {
        "Open"
    }
}

/// Title and body for the human-authored PRs among `new`; None when there is
/// none (an all-bot round notifies nothing).
pub(super) fn compose(new: &[PrInboxItem], lang: &str) -> Option<(String, String)> {
    let humans: Vec<&PrInboxItem> = new.iter().filter(|i| !i.author_is_bot).collect();
    let vi = lang == "vi";
    match humans.as_slice() {
        [] => None,
        [only] => {
            let body = if vi {
                format!("{} nhờ bạn review: {}", only.author_login, line(only))
            } else {
                format!("{} asked you to review: {}", only.author_login, line(only))
            };
            Some(("Puppeteer".to_string(), body))
        }
        many => {
            let count = many.len();
            let title = if vi {
                format!("{count} PR mới cần bạn review")
            } else {
                format!("{count} new PRs to review")
            };
            let mut lines: Vec<String> = many.iter().take(SHOWN).map(|i| line(i)).collect();
            if count > SHOWN {
                let more = count - SHOWN;
                lines.push(if vi { format!("và {more} PR khác") } else { format!("and {more} more") });
            }
            Some((title, lines.join("\n")))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pr_inbox::seen::tests::pr;

    fn bot(number: u64) -> PrInboxItem {
        PrInboxItem { author_login: "dependabot[bot]".into(), author_is_bot: true, ..pr("o", "r", number, &["A"]) }
    }

    #[test]
    fn one_pr_names_the_author_repo_number_and_title() {
        let new = [pr("acme", "web", 7, &["A"])];
        assert_eq!(
            compose(&new, "en"),
            Some(("Puppeteer".into(), "alice asked you to review: acme/web#7 Title 7".into()))
        );
        assert_eq!(
            compose(&new, "vi"),
            Some(("Puppeteer".into(), "alice nhờ bạn review: acme/web#7 Title 7".into()))
        );
    }

    #[test]
    fn four_prs_make_one_grouped_notification_listing_three() {
        let new: Vec<PrInboxItem> = (1..=4).map(|n| pr("o", "r", n, &["A"])).collect();
        assert_eq!(
            compose(&new, "en"),
            Some((
                "4 new PRs to review".into(),
                "o/r#1 Title 1\no/r#2 Title 2\no/r#3 Title 3\nand 1 more".into()
            ))
        );
        assert_eq!(
            compose(&new, "vi"),
            Some((
                "4 PR mới cần bạn review".into(),
                "o/r#1 Title 1\no/r#2 Title 2\no/r#3 Title 3\nvà 1 PR khác".into()
            ))
        );
    }

    #[test]
    fn bots_are_dropped_before_counting() {
        assert_eq!(compose(&[bot(1), bot(2)], "en"), None);
        let (title, body) = compose(&[bot(1), pr("o", "r", 2, &["A"]), bot(3)], "en").unwrap();
        assert_eq!(title, "Puppeteer");
        assert!(body.ends_with("o/r#2 Title 2"));
    }

    #[test]
    fn the_open_button_follows_the_language() {
        assert_eq!(open_label("vi"), "Mở");
        assert_eq!(open_label("en"), "Open");
        assert_eq!(open_label("fr"), "Open");
        // Same words as the run notifications' button.
        assert!(include_str!("../../../src/i18n/locales/vi/runNotify.json").contains(r#""open": "Mở""#));
        assert!(include_str!("../../../src/i18n/locales/en/runNotify.json").contains(r#""open": "Open""#));
    }

    #[test]
    fn anything_but_vi_is_english() {
        let new = [pr("o", "r", 1, &["A"]), pr("o", "r", 2, &["A"])];
        assert_eq!(compose(&new, "fr").unwrap().0, "2 new PRs to review");
        assert_eq!(compose(&new, "vi").unwrap().1, "o/r#1 Title 1\no/r#2 Title 2");
    }
}
