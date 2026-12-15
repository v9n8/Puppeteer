//! Message for a failed sign-in code exchange: built only from the HTTP status
//! and Google's `error` / `error_description`, never from the request (secret,
//! code, verifier) nor the raw body.

use reqwest::StatusCode;
use serde::Deserialize;

/// The Client Secret does not belong to the Client ID. The frontend maps it to
/// a hint pointing at "Change credentials" (lib/googleOauth.ts).
pub(super) const GOOGLE_OAUTH_INVALID_CLIENT: &str = "GOOGLE_OAUTH_INVALID_CLIENT";
// Google's real values are short; the caps only stop a huge body from
// turning into a huge message.
const MAX_CODE_CHARS: usize = 64;
const MAX_DESCRIPTION_CHARS: usize = 300;

#[derive(Deserialize)]
struct TokenErrorBody {
    error: Option<String>,
    error_description: Option<String>,
}

/// `status` + body of a non-success token response → the message for the user.
pub(super) fn token_exchange_error(status: StatusCode, body: &str) -> String {
    let parsed = serde_json::from_str::<TokenErrorBody>(body).ok();
    let code = parsed
        .as_ref()
        .and_then(|b| b.error.as_deref())
        .map(|s| clip(s, MAX_CODE_CHARS))
        .filter(|s| !s.is_empty());
    let Some(code) = code else {
        return format!("Google rejected the sign-in: {status}");
    };
    let description = parsed
        .and_then(|b| b.error_description)
        .map(|s| clip(&s, MAX_DESCRIPTION_CHARS))
        .filter(|s| !s.is_empty());
    let message = match description {
        Some(d) => format!("Google rejected the sign-in ({code}): {d}"),
        None => format!("Google rejected the sign-in ({code})"),
    };
    if code == "invalid_client" {
        format!("{GOOGLE_OAUTH_INVALID_CLIENT}: {message}")
    } else {
        message
    }
}

/// Trimmed, control characters dropped, at most `max` chars (+ "…" when cut).
fn clip(s: &str, max: usize) -> String {
    let clean: Vec<char> = s.trim().chars().filter(|c| !c.is_control()).collect();
    if clean.len() <= max {
        return clean.into_iter().collect();
    }
    let mut out: String = clean[..max].iter().collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_client_gets_the_sentinel_and_googles_reason() {
        let body = r#"{"error":"invalid_client","error_description":"Unauthorized"}"#;
        assert_eq!(
            token_exchange_error(StatusCode::UNAUTHORIZED, body),
            "GOOGLE_OAUTH_INVALID_CLIENT: Google rejected the sign-in (invalid_client): Unauthorized"
        );
    }

    #[test]
    fn other_codes_name_the_code_without_the_sentinel() {
        let body = r#"{"error":"invalid_grant","error_description":"Bad Request"}"#;
        assert_eq!(
            token_exchange_error(StatusCode::BAD_REQUEST, body),
            "Google rejected the sign-in (invalid_grant): Bad Request"
        );
        assert_eq!(
            token_exchange_error(StatusCode::BAD_REQUEST, r#"{"error":"invalid_grant"}"#),
            "Google rejected the sign-in (invalid_grant)"
        );
    }

    #[test]
    fn a_body_without_an_error_code_gives_the_status_line_only() {
        for body in ["<html><body>oops</body></html>", "", r#"{"foo":1}"#, r#"{"error":""}"#] {
            assert_eq!(
                token_exchange_error(StatusCode::BAD_GATEWAY, body),
                "Google rejected the sign-in: 502 Bad Gateway",
                "body: {body}"
            );
        }
    }

    #[test]
    fn huge_or_multibyte_fields_are_capped_and_cleaned() {
        let long = format!("{}\n", "a".repeat(10_000));
        let body = serde_json::json!({ "error": "x".repeat(10_000), "error_description": long }).to_string();
        let msg = token_exchange_error(StatusCode::BAD_REQUEST, &body);
        assert!(msg.chars().count() <= MAX_CODE_CHARS + MAX_DESCRIPTION_CHARS + 40, "{}", msg.len());
        assert!(msg.ends_with('…'));
        assert!(!msg.contains('\n'));

        let body = serde_json::json!({ "error": "invalid_grant", "error_description": "é".repeat(1_000) }).to_string();
        let msg = token_exchange_error(StatusCode::BAD_REQUEST, &body);
        assert!(msg.ends_with('…'));
        assert!(msg.chars().count() <= MAX_CODE_CHARS + MAX_DESCRIPTION_CHARS + 40);
    }
}
