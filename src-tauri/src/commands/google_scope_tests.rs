//! Scope set of a sign-in: the Calendar screen asks for Calendar + email only, Settings (no set, or
//! `full`) for everything as before; any other set is refused with a coded error. A calendar-only
//! account then misses exactly Drive and Gmail, which Settings' "Login" grants.

use super::*;

fn tokens(scopes: &str) -> Vec<&str> {
    scopes.split_whitespace().collect()
}

#[test]
fn calendar_scope_set_asks_only_for_calendar_and_email() {
    let scopes = consent_scopes(Some("calendar")).unwrap();
    assert_eq!(
        tokens(scopes),
        [
            "https://www.googleapis.com/auth/calendar.readonly",
            "https://www.googleapis.com/auth/calendar.events",
            "https://www.googleapis.com/auth/userinfo.email",
            "openid",
        ]
    );
}

#[test]
fn full_or_absent_scope_set_keeps_every_scope() {
    assert_eq!(consent_scopes(None).unwrap(), SCOPES);
    assert_eq!(consent_scopes(Some("full")).unwrap(), SCOPES);
}

#[test]
fn unknown_scope_set_is_a_coded_error() {
    for bad in ["drive", "", "Calendar", " calendar", "full "] {
        let err = consent_scopes(Some(bad)).unwrap_err();
        assert!(err.starts_with("invalid_scope_set: "), "{bad:?} gave {err}");
    }
}

#[test]
fn calendar_only_account_misses_drive_and_gmail() {
    assert_eq!(
        missing_scopes(CALENDAR_SCOPES),
        [
            "https://www.googleapis.com/auth/drive",
            "https://www.googleapis.com/auth/gmail.modify",
        ]
    );
}

#[test]
fn calendar_scopes_are_a_subset_of_the_full_set() {
    let full = tokens(SCOPES);
    for s in tokens(CALENDAR_SCOPES) {
        assert!(full.contains(&s), "{s} is not in SCOPES");
    }
}
