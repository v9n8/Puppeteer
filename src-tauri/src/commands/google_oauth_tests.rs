use super::*;
use tokio::io::AsyncWriteExt;

const PORT: u16 = 51234;
const STATE: &str = "s-1";

fn check(pasted: &str) -> Result<PastedRedirect, PasteError> {
    check_pasted_redirect(pasted, PORT, STATE)
}

async fn send(port: u16, target: &str) -> tokio::net::TcpStream {
    let mut s = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    s
}

async fn listener() -> (TcpListener, u16) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

fn paste(port: u16, query: &str) -> String {
    format!("http://127.0.0.1:{port}/?{query}")
}

// ---------------------------------------------------------------------------
// check_pasted_redirect (pure)
// ---------------------------------------------------------------------------

#[test]
fn a_matching_address_gives_its_code() {
    let got = check(&paste(PORT, "state=s-1&code=4%2F0Abc&scope=openid"));
    assert_eq!(got, Ok(PastedRedirect::Code("4/0Abc".into())));
}

#[test]
fn whitespace_around_the_address_is_accepted() {
    let got = check(&format!("  \n{}\t ", paste(PORT, "code=c1&state=s-1")));
    assert_eq!(got, Ok(PastedRedirect::Code("c1".into())));
}

#[test]
fn the_path_and_extra_params_are_ignored() {
    let got = check(&format!("http://127.0.0.1:{PORT}/cb?authuser=0&state=s-1&prompt=consent&code=c1"));
    assert_eq!(got, Ok(PastedRedirect::Code("c1".into())));
}

#[test]
fn a_wrong_or_missing_state_is_refused() {
    assert_eq!(check(&paste(PORT, "state=other&code=c1")), Err(PasteError::StateMismatch));
    assert_eq!(check(&paste(PORT, "code=c1")), Err(PasteError::StateMismatch));
    assert_eq!(check(&format!("http://127.0.0.1:{PORT}/")), Err(PasteError::StateMismatch));
}

#[test]
fn another_address_is_refused() {
    for pasted in [
        paste(PORT + 1, "state=s-1&code=c1"),
        format!("http://localhost:{PORT}/?state=s-1&code=c1"),
        format!("http://192.168.1.5:{PORT}/?state=s-1&code=c1"),
        format!("https://127.0.0.1:{PORT}/?state=s-1&code=c1"),
        "http://127.0.0.1/?state=s-1&code=c1".to_string(),
    ] {
        assert_eq!(check(&pasted), Err(PasteError::WrongAddress), "{pasted}");
    }
}

#[test]
fn a_missing_or_empty_code_is_refused() {
    assert_eq!(check(&paste(PORT, "state=s-1")), Err(PasteError::NoCode));
    assert_eq!(check(&paste(PORT, "state=s-1&code=")), Err(PasteError::NoCode));
}

#[test]
fn a_denial_with_the_right_state_is_reported() {
    let got = check(&paste(PORT, "error=access_denied&state=s-1"));
    assert_eq!(got, Ok(PastedRedirect::Denied("access_denied".into())));
}

#[test]
fn empty_and_non_url_text_is_refused() {
    assert_eq!(check(""), Err(PasteError::Empty));
    assert_eq!(check("   \n"), Err(PasteError::Empty));
    assert_eq!(check("not a url"), Err(PasteError::NotUrl));
    assert_eq!(check("4/0AbcCodeOnly"), Err(PasteError::NotUrl));
}

#[test]
fn refusals_never_carry_the_pasted_value() {
    let secret = "SECRETCODE";
    for pasted in [
        format!("http://127.0.0.1:{PORT}/?state=nope&code={secret}"),
        format!("http://localhost:{PORT}/?state=s-1&code={secret}"),
        secret.to_string(),
    ] {
        let err = check(&pasted).unwrap_err();
        assert!(!err.sentinel().contains(secret));
        assert!(!err.sentinel().contains(STATE));
        assert!(err.sentinel().starts_with("GOOGLE_PASTE_"));
    }
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

#[test]
fn register_refuses_a_duplicate_empty_or_overlong_id() {
    let (_guard, _a, _rx) = register("t-dup", 1, STATE).unwrap();
    assert!(register("t-dup", 1, STATE).is_err());
    assert!(register("", 1, STATE).is_err());
    assert!(register(&"x".repeat(65), 1, STATE).is_err());
}

#[tokio::test]
async fn an_ended_attempt_is_removed() {
    let (guard, _a, _rx) = register("t-ended", 1, STATE).unwrap();
    drop(guard);
    let err = submit_google_oauth_redirect("t-ended".into(), paste(1, "state=s-1&code=c1")).await;
    assert_eq!(err.unwrap_err(), GOOGLE_OAUTH_NO_ATTEMPT);
    assert_eq!(cancel_google_oauth("t-ended".into()).await, Ok(()));
}

// ---------------------------------------------------------------------------
// wait_for_code: the race between the listener, a paste, cancel and the budget
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_paste_finishes_the_wait_and_the_listener_then_closes() {
    let (l, port) = listener().await;
    let (guard, a, rx) = register("t-paste", port, STATE).unwrap();
    let (got, submitted) = tokio::join!(
        wait_for_code(&l, STATE, rx, &a.cancel, Duration::from_secs(10)),
        async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            // A refused paste leaves the attempt waiting for a good one.
            let bad = submit_google_oauth_redirect("t-paste".into(), paste(port, "state=nope&code=c0")).await;
            assert_eq!(bad.unwrap_err(), "GOOGLE_PASTE_STATE_MISMATCH");
            submit_google_oauth_redirect("t-paste".into(), paste(port, "state=s-1&code=C1")).await
        }
    );
    assert_eq!(got.unwrap(), "C1");
    assert_eq!(submitted, Ok(()));

    // One paste only.
    let again = submit_google_oauth_redirect("t-paste".into(), paste(port, "state=s-1&code=C2")).await;
    assert_eq!(again.unwrap_err(), GOOGLE_OAUTH_NO_ATTEMPT);

    drop(l);
    drop(guard);
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err());
}

#[tokio::test]
async fn the_loopback_redirect_wins_and_a_later_paste_is_refused() {
    let (l, port) = listener().await;
    let (_guard, a, rx) = register("t-loop", port, STATE).unwrap();
    let (got, _stream) = tokio::join!(
        wait_for_code(&l, STATE, rx, &a.cancel, Duration::from_secs(10)),
        send(port, "/?code=L1&state=s-1"),
    );
    assert_eq!(got.unwrap(), "L1");
    let late = submit_google_oauth_redirect("t-loop".into(), paste(port, "state=s-1&code=P1")).await;
    assert_eq!(late.unwrap_err(), GOOGLE_OAUTH_NO_ATTEMPT);
}

#[tokio::test]
async fn cancel_ends_the_wait() {
    let (l, port) = listener().await;
    let (guard, a, rx) = register("t-cancel", port, STATE).unwrap();
    let (got, cancelled) = tokio::join!(
        wait_for_code(&l, STATE, rx, &a.cancel, Duration::from_secs(10)),
        async {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel_google_oauth("t-cancel".into()).await
        }
    );
    assert_eq!(got.unwrap_err(), GOOGLE_OAUTH_CANCELLED);
    assert_eq!(cancelled, Ok(()));
    drop(guard);
    let late = submit_google_oauth_redirect("t-cancel".into(), paste(port, "state=s-1&code=c1")).await;
    assert_eq!(late.unwrap_err(), GOOGLE_OAUTH_NO_ATTEMPT);
}

#[tokio::test]
async fn the_wait_is_bounded() {
    let (l, port) = listener().await;
    let (_guard, a, rx) = register("t-budget", port, STATE).unwrap();
    let got = wait_for_code(&l, STATE, rx, &a.cancel, Duration::from_millis(50)).await;
    assert_eq!(got.unwrap_err(), "Timed out waiting for Google authorization (10 min).");
    assert!(WAIT_BUDGET <= Duration::from_secs(10 * 60));
}

#[tokio::test]
async fn a_pasted_denial_ends_the_wait_like_the_loopback_one() {
    let (l, port) = listener().await;
    let (_guard, a, rx) = register("t-deny", port, STATE).unwrap();
    let (got, submitted) = tokio::join!(
        wait_for_code(&l, STATE, rx, &a.cancel, Duration::from_secs(10)),
        submit_google_oauth_redirect("t-deny".into(), paste(port, "error=access_denied&state=s-1")),
    );
    assert_eq!(got.unwrap_err(), "Authorization denied: access_denied");
    assert_eq!(submitted, Ok(()));
}
