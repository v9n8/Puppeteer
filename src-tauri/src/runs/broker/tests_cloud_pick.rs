//! `pick_cloud_index` selector precedence: id, then label, then other names.

use super::git_pick::{pick_cloud_index, CloudPickError};

/// (id, [label, other names...])
type Acc = (&'static str, Vec<&'static str>);

fn pick<'a>(accounts: &'a [Acc], selector: &'a str) -> Result<Option<usize>, CloudPickError<'a>> {
    pick_cloud_index("Azure", accounts, |a| a.0, |a| a.1.clone(), None, Some(selector))
}

/// B sorts first but only its subscription is called `Prod`; A is labelled `Prod`.
fn label_vs_subscription() -> Vec<Acc> {
    vec![
        ("b", vec!["Alpha", "Prod"]),
        ("a", vec!["Prod", "Contoso"]),
    ]
}

#[test]
fn label_beats_another_accounts_subscription_name() {
    assert_eq!(pick(&label_vs_subscription(), "Prod"), Ok(Some(1)));
    assert_eq!(pick(&label_vs_subscription(), " prod "), Ok(Some(1)));
}

#[test]
fn subscription_name_still_selects_when_no_label_clashes() {
    assert_eq!(pick(&label_vs_subscription(), "Contoso"), Ok(Some(1)));
}

#[test]
fn aws_profile_name_still_selects() {
    let accounts: Vec<Acc> = vec![
        ("1", vec!["main", "111", "main-sso"]),
        ("2", vec!["prod", "222", "prod-sso"]),
    ];
    assert_eq!(pick(&accounts, "main-sso"), Ok(Some(0)));
}

#[test]
fn id_beats_label() {
    let accounts: Vec<Acc> = vec![("x", vec!["y"]), ("y", vec!["z"])];
    assert_eq!(pick(&accounts, "y"), Ok(Some(1)));
}

#[test]
fn unknown_selector_is_an_error() {
    assert_eq!(pick(&label_vs_subscription(), "nope"), Err(CloudPickError::Unknown("nope")));
}
