use super::error::{code_for_forbidden, code_for_reqwest, code_for_token_rejection, retry_after_secs};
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
    reply_once_with(status_line, "", body).await
}

/// [`reply_once`] with extra header lines, each ending in `\r\n`.
async fn reply_once_with(
    status_line: &'static str,
    headers: &'static str,
    body: &'static str,
) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        let (mut s, _) = l.accept().await.unwrap();
        let mut buf = [0u8; 2048];
        // Take the request off the socket before replying; its size is not needed.
        let _request_len = s.read(&mut buf).await.unwrap();
        let reply = format!(
            "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\n{headers}\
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
async fn a_403_for_a_rate_limit_is_a_rate_limit_with_its_reason() {
    let err = reply_error("403 Forbidden", google_403!("rateLimitExceeded")).await;
    assert_eq!(err.code, AccountErrorCode::RateLimit);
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
fn forbidden_reasons_split_into_permission_rate_limit_and_everything_else() {
    for reason in ["insufficientPermissions", "forbidden", "accessDenied"] {
        assert_eq!(code_for_forbidden(Some(reason)), AccountErrorCode::Scope, "{reason}");
    }
    for reason in ["rateLimitExceeded", "userRateLimitExceeded"] {
        assert_eq!(code_for_forbidden(Some(reason)), AccountErrorCode::RateLimit, "{reason}");
    }
    for reason in [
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
async fn a_server_error_is_other_and_a_429_is_a_rate_limit() {
    assert_eq!(api_code("500 Internal Server Error").await, AccountErrorCode::Other);
    assert_eq!(api_code("429 Too Many Requests").await, AccountErrorCode::RateLimit);
}

// Google answers a revoked or expired refresh token with 400 invalid_grant.
#[tokio::test]
async fn a_rejected_token_refresh_is_an_auth_error_unless_the_server_failed() {
    assert_eq!(token_code("400 Bad Request").await, AccountErrorCode::Auth);
    assert_eq!(token_code("401 Unauthorized").await, AccountErrorCode::Auth);
    assert_eq!(token_code("503 Service Unavailable").await, AccountErrorCode::Other);
}

// A 429 from the token endpoint only asks to wait: "sign in again" would be wrong.
#[tokio::test]
async fn a_rate_limited_token_refresh_is_a_rate_limit() {
    assert_eq!(token_code("429 Too Many Requests").await, AccountErrorCode::RateLimit);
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
            retry_after_secs: None,
        },
    );
    assert_eq!(
        serde_json::to_value(&err).unwrap(),
        json!({
            "account_id": "a1",
            "account_label": "Work",
            "code": "scope",
            "message": "calendarList rejected: 403",
            "retry_after_secs": null,
        })
    );
    let limited = AccountError::new(
        "a1".into(),
        "Work".into(),
        FetchError {
            code: AccountErrorCode::RateLimit,
            message: "events rejected: HTTP 429 Too Many Requests".into(),
            retry_after_secs: Some(24),
        },
    );
    let value = serde_json::to_value(&limited).unwrap();
    assert_eq!(value["code"], json!("rate_limit"));
    assert_eq!(value["retry_after_secs"], json!(24));
}

/// The error `check_reply` gives for a reply with these extra headers.
async fn reply_error_with(
    status_line: &'static str,
    headers: &'static str,
    body: &'static str,
) -> FetchError {
    let resp = reqwest::get(reply_once_with(status_line, headers, body).await).await.unwrap();
    check_reply(resp, "events rejected").await.unwrap_err()
}

#[tokio::test]
async fn check_reply_reads_retry_after_seconds_only() {
    let e = reply_error_with("429 Too Many Requests", "Retry-After: 24\r\n", "{}").await;
    assert_eq!((e.code, e.retry_after_secs), (AccountErrorCode::RateLimit, Some(24)));
    let date = reply_error_with(
        "403 Forbidden",
        "Retry-After: Wed, 21 Oct 2026 07:28:00 GMT\r\n",
        google_403!("rateLimitExceeded"),
    )
    .await;
    assert_eq!((date.code, date.retry_after_secs), (AccountErrorCode::RateLimit, None));
    let none = reply_error("429 Too Many Requests", "{}").await;
    assert_eq!(none.retry_after_secs, None);
}

#[test]
fn retry_after_is_whole_seconds_capped_at_an_hour() {
    use reqwest::header::{HeaderMap, HeaderValue, RETRY_AFTER};
    let read = |v: &'static str| {
        let mut h = HeaderMap::new();
        h.insert(RETRY_AFTER, HeaderValue::from_static(v));
        retry_after_secs(&h)
    };
    assert_eq!(read("24"), Some(24));
    assert_eq!(read(" 7 "), Some(7));
    assert_eq!(read("86400"), Some(3600));
    assert_eq!(read("99999999999999999999999"), Some(3600));
    // A zero wait would make the UI retry at once; garbage is not a wait.
    for bad in ["0", "-1", "abc", "", "1.5", "Wed, 21 Oct 2026 07:28:00 GMT"] {
        assert_eq!(read(bad), None, "{bad:?}");
    }
    assert_eq!(retry_after_secs(&HeaderMap::new()), None);
}

// Without Google's JSON the status still decides: 429 asks to wait, a bare 403 is unknown.
#[tokio::test]
async fn an_error_reply_without_google_json_is_coded_by_its_status() {
    let html = reply_error("429 Too Many Requests", "<html>slow down</html>").await;
    assert_eq!(html.code, AccountErrorCode::RateLimit);
    assert_eq!(reply_error("403 Forbidden", "").await.code, AccountErrorCode::Other);
}

/// The write error `parse_event_response` gives for a reply with this status and body.
async fn write_error(status_line: &'static str, body: &'static str) -> String {
    let resp = reqwest::get(reply_once(status_line, body).await).await.unwrap();
    match parse_event_response(resp, "Update").await {
        Ok(_) => panic!("{status_line} parsed as an event"),
        Err(e) => e,
    }
}

#[tokio::test]
async fn a_rejected_write_starts_with_the_code_of_its_cause() {
    let cases = [
        ("401 Unauthorized", "{}", "calendar_auth: "),
        ("403 Forbidden", google_403!("insufficientPermissions"), "calendar_scope: "),
        ("403 Forbidden", google_403!("rateLimitExceeded"), "calendar_rate_limit: "),
        ("403 Forbidden", google_403!("userRateLimitExceeded"), "calendar_rate_limit: "),
        ("429 Too Many Requests", "", "calendar_rate_limit: "),
        ("500 Internal Server Error", "", "calendar_failed: "),
    ];
    for (status, body, prefix) in cases {
        let e = write_error(status, body).await;
        assert!(e.starts_with(prefix), "{status}: {e}");
    }
}

// Google's short message is kept as the detail; the whole body is not dumped.
#[tokio::test]
async fn a_rejected_write_keeps_googles_message() {
    let e = write_error(
        "400 Bad Request",
        r#"{"error":{"code":400,"message":"Invalid start time.","errors":[{"reason":"invalid"}]}}"#,
    )
    .await;
    assert_eq!(
        e,
        "calendar_failed: Update event rejected: HTTP 400 Bad Request, reason invalid: Invalid start time."
    );
}

#[tokio::test]
async fn an_unreadable_written_event_is_a_failed_write() {
    let e = {
        let resp = reqwest::get(reply_once("200 OK", "not json").await).await.unwrap();
        parse_event_response(resp, "Create").await.err().unwrap()
    };
    assert!(e.starts_with("calendar_failed: Failed to parse create response: "), "{e}");
}

#[tokio::test]
async fn a_write_without_a_reply_is_a_network_error() {
    let refused_port = {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap().port()
    };
    let refused = reqwest::get(format!("http://127.0.0.1:{refused_port}/")).await.unwrap_err();
    let refused = FetchError::from_reqwest("Create event request failed", refused).into_write_error();
    assert!(refused.starts_with("calendar_network: "), "{refused}");

    // A server that takes the connection and never answers.
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let silent = tokio::spawn(async move {
        let (_socket, _) = l.accept().await.unwrap();
        tokio::time::sleep(Duration::from_secs(10)).await;
    });
    let client = reqwest::Client::builder().timeout(Duration::from_millis(200)).build().unwrap();
    let timeout = client.get(format!("http://127.0.0.1:{port}/")).send().await.unwrap_err();
    silent.abort();
    assert!(timeout.is_timeout(), "{timeout}");
    let timeout = FetchError::from_reqwest("Update event request failed", timeout).into_write_error();
    assert!(timeout.starts_with("calendar_network: "), "{timeout}");
}

#[tokio::test]
async fn a_delete_succeeds_when_gone_and_codes_any_other_failure() {
    for status in ["204 No Content", "410 Gone"] {
        let resp = reqwest::get(reply_once(status, "").await).await.unwrap();
        assert_eq!(check_delete_reply(resp).await, Ok(()), "{status}");
    }
    let resp = reqwest::get(reply_once("403 Forbidden", google_403!("rateLimitExceeded")).await)
        .await
        .unwrap();
    let e = check_delete_reply(resp).await.unwrap_err();
    assert!(e.starts_with("calendar_rate_limit: Delete event rejected: "), "{e}");
}

#[test]
fn forgetting_an_access_token_drops_only_that_account() {
    let keep = "gc-test-keep";
    let drop_id = "gc-test-forget";
    {
        let mut cache = token_cache().lock().unwrap();
        let exp = Instant::now() + Duration::from_secs(60);
        cache.insert(keep.into(), ("t1".into(), exp));
        cache.insert(drop_id.into(), ("t2".into(), exp));
    }
    forget_access_token(drop_id);
    // An unknown id is a no-op.
    forget_access_token("gc-test-never-cached");
    let mut cache = token_cache().lock().unwrap();
    assert!(!cache.contains_key(drop_id));
    assert!(cache.remove(keep).is_some());
}

/// A calendarList entry with Google's own `selected` / `primary` flags.
fn cal(id: &str, selected: bool, primary: bool) -> CalendarListEntry {
    serde_json::from_value(json!({ "id": id, "selected": selected, "primary": primary })).unwrap()
}

/// Work (primary), Team (selected), Birthdays (hidden in Google).
fn account_calendars() -> Vec<CalendarListEntry> {
    vec![cal("work", true, true), cal("team", true, false), cal("birthdays", false, false)]
}

fn wanted_ids(shown: Option<&[String]>) -> Vec<String> {
    wanted_calendars("a", account_calendars(), shown).into_iter().map(|c| c.id).collect()
}

fn list(entries: &[&str]) -> Vec<String> {
    entries.iter().map(|e| e.to_string()).collect()
}

#[test]
fn wanted_calendars_without_a_choice_keeps_selected_or_primary() {
    assert_eq!(wanted_ids(None), ["work", "team"]);
}

#[test]
fn wanted_calendars_takes_only_the_named_ones_even_unselected() {
    assert_eq!(wanted_ids(Some(&list(&["a|birthdays", "a|team"]))), ["team", "birthdays"]);
}

#[test]
fn an_account_the_choice_does_not_name_keeps_google_default() {
    // An empty list names no account at all, like no choice.
    assert_eq!(wanted_ids(Some(&list(&["b|work"]))), ["work", "team"]);
    assert_eq!(wanted_ids(Some(&[])), ["work", "team"]);
}

#[test]
fn an_empty_calendar_marker_hides_every_calendar_of_the_account() {
    assert!(wanted_ids(Some(&list(&["a|", "b|work"]))).is_empty());
}

#[test]
fn unknown_or_malformed_entries_are_ignored() {
    // Another source's ids, an entry without `|` and a removed calendar match nothing.
    let shown = list(&["puppeteer|schedules", "work", "a|gone", "a|team"]);
    assert_eq!(wanted_ids(Some(&shown)), ["team"]);
    // Only unmatched entries for the account: it shows nothing rather than erroring.
    assert!(wanted_ids(Some(&list(&["a|gone"]))).is_empty());
}

#[test]
fn a_calendar_id_holding_a_bar_matches_whole() {
    let cals = vec![cal("x|y@group.calendar.google.com", false, false), cal("x", true, false)];
    let shown = list(&["a|x|y@group.calendar.google.com"]);
    let ids: Vec<String> = wanted_calendars("a", cals, Some(&shown)).into_iter().map(|c| c.id).collect();
    assert_eq!(ids, ["x|y@group.calendar.google.com"]);
}

#[test]
fn calendar_meta_serialises_google_selected_flag() {
    let meta = CalendarMeta {
        account_id: "a".into(),
        account_label: "A".into(),
        calendar_id: "team".into(),
        summary: "Team".into(),
        bg_color: None,
        primary: false,
        selected: true,
        access_role: Some("reader".into()),
    };
    assert_eq!(serde_json::to_value(&meta).unwrap()["selected"], json!(true));
}
