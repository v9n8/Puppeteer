use super::error::{code_for_forbidden, code_for_reqwest};
use super::*;
use serde_json::json;

/// A Google event as the events list returns it, with or without a summary.
fn entry(summary: Option<&str>) -> EventEntry {
    let mut ev = json!({
        "id": "e1",
        "start": { "dateTime": "2026-12-28T09:00:00+07:00" },
        "end": { "dateTime": "2026-12-28T10:00:00+07:00" },
    });
    if let Some(s) = summary {
        ev["summary"] = json!(s);
    }
    serde_json::from_value(ev).unwrap()
}

// The UI shows its own translated placeholder for an empty title, so the
// backend must not bake an English one into the data.
#[test]
fn an_event_without_a_summary_has_an_empty_title() {
    let ev = map_event_entry(entry(None), "a", "A", "c", "C", None).unwrap();
    assert_eq!(ev.title, "");
}

#[test]
fn an_event_with_a_summary_keeps_it() {
    let ev = map_event_entry(entry(Some("Standup")), "a", "A", "c", "C", None).unwrap();
    assert_eq!(ev.title, "Standup");
}

fn map(ev: serde_json::Value) -> Option<CalEvent> {
    map_event_entry(serde_json::from_value(ev).unwrap(), "a", "A", "c", "C", None)
}

#[test]
fn a_cancelled_event_is_dropped() {
    let ev = json!({ "id": "e1", "status": "cancelled", "start": { "date": "2026-12-28" } });
    assert!(map(ev).is_none());
}

// A grid cannot place an event without a start, so it is skipped.
#[test]
fn an_event_without_a_start_is_dropped() {
    assert!(map(json!({ "id": "e1", "summary": "x" })).is_none());
    assert!(map(json!({ "id": "e1", "start": {} })).is_none());
}

#[test]
fn a_date_start_is_all_day() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "end": { "date": "2026-12-29" },
    }))
    .unwrap();
    assert!(ev.all_day);
    assert_eq!(ev.start, "2026-12-28");
    assert_eq!(ev.end, "2026-12-29");
}

#[test]
fn a_date_time_start_is_not_all_day() {
    let ev = map_event_entry(entry(None), "a", "A", "c", "C", None).unwrap();
    assert!(!ev.all_day);
    assert_eq!(ev.start, "2026-12-28T09:00:00+07:00");
}

#[test]
fn hangout_link_wins_over_conference_data() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "hangoutLink": "https://meet.google.com/hangout",
        "conferenceData": { "entryPoints": [
            { "entryPointType": "video", "uri": "https://meet.google.com/video" },
        ] },
    }))
    .unwrap();
    assert_eq!(ev.meet_link.as_deref(), Some("https://meet.google.com/hangout"));
}

#[test]
fn conference_data_gives_the_first_video_entry_point() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "conferenceData": { "entryPoints": [
            { "entryPointType": "phone", "uri": "tel:+1-555-0100" },
            { "entryPointType": "video", "uri": "https://meet.google.com/first" },
            { "entryPointType": "video", "uri": "https://meet.google.com/second" },
        ] },
    }))
    .unwrap();
    assert_eq!(ev.meet_link.as_deref(), Some("https://meet.google.com/first"));
}

#[test]
fn no_video_entry_point_means_no_meet_link() {
    let ev = map(json!({
        "id": "e1",
        "start": { "date": "2026-12-28" },
        "conferenceData": { "entryPoints": [
            { "entryPointType": "phone", "uri": "tel:+1-555-0100" },
        ] },
    }))
    .unwrap();
    assert_eq!(ev.meet_link, None);
}

#[test]
fn normalize_dt_without_a_value_is_empty_and_not_all_day() {
    assert_eq!(normalize_dt(None), (String::new(), false));
    let empty: EventDateTime = serde_json::from_value(json!({})).unwrap();
    assert_eq!(normalize_dt(Some(&empty)), (String::new(), false));
}

// Calendar ids such as `user@example.com` or `...#holiday@group...` go into
// the URL path, so reserved characters must be escaped byte by byte.
#[test]
fn urlencoding_component_escapes_reserved_and_utf8_bytes() {
    assert_eq!(urlencoding_component("a@b.com#x y"), "a%40b.com%23x%20y");
    assert_eq!(urlencoding_component("é"), "%C3%A9");
    assert_eq!(urlencoding_component("AZaz09-_.~"), "AZaz09-_.~");
}

// ---- Account error codes ----------------------------------------------------

/// Serve one canned HTTP reply on 127.0.0.1 and return the URL to call.
async fn reply_once(status_line: &'static str, body: &'static str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        // Take the request off the socket before replying; its size is not needed.
        let _request_len = s.read(&mut buf).await.unwrap();
        let reply = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(reply.as_bytes()).await.unwrap();
    });
    format!("http://127.0.0.1:{port}/")
}

/// The reqwest error a Google call fails with when the reply has this status.
async fn status_error(status_line: &'static str) -> reqwest::Error {
    let url = reply_once(status_line, "{}").await;
    reqwest::get(url).await.unwrap().error_for_status().unwrap_err()
}

/// The code of a Google API reply with this status.
async fn api_code(status_line: &'static str) -> AccountErrorCode {
    code_for_reqwest(&status_error(status_line).await)
}

/// The code of a token endpoint reply with this status.
async fn token_code(status_line: &'static str) -> AccountErrorCode {
    code_for_token_rejection(&status_error(status_line).await)
}

#[tokio::test]
async fn a_401_reply_is_an_auth_error() {
    assert_eq!(api_code("401 Unauthorized").await, AccountErrorCode::Auth);
}

// Without Google's reason a 403 may be a rate limit as well as a permission.
#[tokio::test]
async fn a_bare_403_status_is_other() {
    assert_eq!(api_code("403 Forbidden").await, AccountErrorCode::Other);
}

/// The error `check_reply` gives for a reply with this status and body.
async fn reply_error(status_line: &'static str, body: &'static str) -> FetchError {
    let resp = reqwest::get(reply_once(status_line, body).await).await.unwrap();
    check_reply(resp, "calendarList rejected").await.unwrap_err()
}

/// A Google error body with one `error.errors[].reason`.
macro_rules! google_403 {
    ($reason:literal) => {
        concat!(
            r#"{"error":{"code":403,"message":"m","errors":[{"domain":"global","reason":""#,
            $reason,
            r#"","message":"m"}]}}"#
        )
    };
}

#[tokio::test]
async fn a_403_for_missing_permission_is_a_scope_error_with_its_reason() {
    let err = reply_error("403 Forbidden", google_403!("insufficientPermissions")).await;
    assert_eq!(err.code, AccountErrorCode::Scope);
    assert!(err.message.contains("insufficientPermissions"), "{}", err.message);
    assert!(err.message.starts_with("calendarList rejected: "), "{}", err.message);
}

#[tokio::test]
async fn a_403_for_a_rate_limit_is_other_with_its_reason() {
    let err = reply_error("403 Forbidden", google_403!("rateLimitExceeded")).await;
    assert_eq!(err.code, AccountErrorCode::Other);
    assert!(err.message.contains("rateLimitExceeded"), "{}", err.message);
}

#[tokio::test]
async fn a_403_with_an_unknown_reason_or_no_json_is_other() {
    let unknown = reply_error("403 Forbidden", google_403!("somethingNew")).await;
    assert_eq!(unknown.code, AccountErrorCode::Other);
    let not_json = reply_error("403 Forbidden", "<html>no</html>").await;
    assert_eq!(not_json.code, AccountErrorCode::Other);
}

#[tokio::test]
async fn check_reply_codes_a_401_and_passes_a_success_through() {
    assert_eq!(reply_error("401 Unauthorized", "{}").await.code, AccountErrorCode::Auth);
    let resp = reqwest::get(reply_once("200 OK", "{}").await).await.unwrap();
    assert!(check_reply(resp, "x").await.is_ok());
}

#[test]
fn forbidden_reasons_split_into_permission_and_everything_else() {
    for reason in ["insufficientPermissions", "forbidden", "accessDenied"] {
        assert_eq!(code_for_forbidden(Some(reason)), AccountErrorCode::Scope, "{reason}");
    }
    for reason in [
        "rateLimitExceeded",
        "userRateLimitExceeded",
        "quotaExceeded",
        "dailyLimitExceeded",
        "accessNotConfigured",
        "somethingNew",
    ] {
        assert_eq!(code_for_forbidden(Some(reason)), AccountErrorCode::Other, "{reason}");
    }
    assert_eq!(code_for_forbidden(None), AccountErrorCode::Other);
}

#[tokio::test]
async fn a_server_error_or_rate_limit_is_other() {
    assert_eq!(api_code("500 Internal Server Error").await, AccountErrorCode::Other);
    assert_eq!(api_code("429 Too Many Requests").await, AccountErrorCode::Other);
}

// Google answers a revoked or expired refresh token with 400 invalid_grant.
#[tokio::test]
async fn a_rejected_token_refresh_is_an_auth_error_unless_the_server_failed() {
    assert_eq!(token_code("400 Bad Request").await, AccountErrorCode::Auth);
    assert_eq!(token_code("401 Unauthorized").await, AccountErrorCode::Auth);
    assert_eq!(token_code("503 Service Unavailable").await, AccountErrorCode::Other);
}

#[tokio::test]
async fn a_refused_connection_is_a_network_error() {
    // Bind then drop: nothing listens on the port any more.
    let port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let e = reqwest::get(format!("http://127.0.0.1:{port}/")).await.unwrap_err();
    assert_eq!(code_for_reqwest(&e), AccountErrorCode::Network);
}

#[tokio::test]
async fn an_unreadable_reply_body_is_other() {
    let url = reply_once("200 OK", "not json").await;
    let resp = reqwest::get(url).await.unwrap();
    let e = resp.json::<serde_json::Value>().await.unwrap_err();
    assert_eq!(code_for_reqwest(&e), AccountErrorCode::Other);
}

#[test]
fn a_missing_account_token_is_auth_and_missing_client_creds_are_other() {
    assert_eq!(FetchError::no_account_token().code, AccountErrorCode::Auth);
    assert_eq!(FetchError::no_client_creds().code, AccountErrorCode::Other);
}

// The UI picks its translated sentence from `code`; `message` stays the raw detail.
#[test]
fn an_account_error_serializes_its_code_in_snake_case() {
    let err = AccountError::new(
        "a1".into(),
        "Work".into(),
        FetchError {
            code: AccountErrorCode::Scope,
            message: "calendarList rejected: 403".into(),
        },
    );
    assert_eq!(
        serde_json::to_value(&err).unwrap(),
        json!({
            "account_id": "a1",
            "account_label": "Work",
            "code": "scope",
            "message": "calendarList rejected: 403",
        })
    );
}
