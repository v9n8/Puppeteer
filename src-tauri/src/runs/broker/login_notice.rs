//! OS notifications for a cloud session that needs a new sign-in, in the app's
//! language (`runs::language_prompt::app_language`), like
//! `runs::disk_space::notice_text`.

/// Title and body when a run's Azure command was blocked: the linked account is signed out.
pub fn azure_notice(lang: &str) -> (&'static str, &'static str) {
    if lang == "vi" {
        ("Cần đăng nhập Azure", "Một lệnh Azure của Session bị chặn. Mở Puppeteer → Cài đặt → Azure để đăng nhập lại.")
    } else {
        ("Azure sign-in required", "A run's Azure command was blocked. Open Puppeteer → Settings → Azure to sign in again.")
    }
}

/// Title and body when a run's aws command was blocked: the linked SSO session expired.
pub fn aws_sso_notice(lang: &str) -> (&'static str, &'static str) {
    if lang == "vi" {
        ("Phiên AWS SSO đã hết hạn", "Một lệnh aws của Session bị chặn. Mở Puppeteer → Cài đặt → AWS để đăng nhập lại.")
    } else {
        ("AWS SSO session expired", "A run's aws command was blocked. Open Puppeteer → Settings → AWS to sign in again.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn azure_and_aws_notices_follow_the_app_language() {
        let azure_en = (
            "Azure sign-in required",
            "A run's Azure command was blocked. Open Puppeteer → Settings → Azure to sign in again.",
        );
        let aws_en = (
            "AWS SSO session expired",
            "A run's aws command was blocked. Open Puppeteer → Settings → AWS to sign in again.",
        );
        assert_eq!(azure_notice("en"), azure_en);
        assert_eq!(aws_sso_notice("en"), aws_en);
        assert_eq!(
            azure_notice("vi"),
            ("Cần đăng nhập Azure", "Một lệnh Azure của Session bị chặn. Mở Puppeteer → Cài đặt → Azure để đăng nhập lại.")
        );
        assert_eq!(
            aws_sso_notice("vi"),
            ("Phiên AWS SSO đã hết hạn", "Một lệnh aws của Session bị chặn. Mở Puppeteer → Cài đặt → AWS để đăng nhập lại.")
        );
        for other in ["fr", ""] {
            assert_eq!(azure_notice(other), azure_en, "{other:?} falls back to English");
            assert_eq!(aws_sso_notice(other), aws_en, "{other:?} falls back to English");
        }
    }

    fn broker_src() -> String {
        include_str!("mod.rs").replace("\r\n", "\n")
    }

    #[test]
    fn the_broker_keeps_no_english_notice_literal() {
        let src = broker_src();
        assert!(!src.contains("\"Azure sign-in required\""));
        assert!(!src.contains("\"AWS SSO session expired\""));
        assert!(src.contains("login_notice::azure_notice("));
        assert!(src.contains("login_notice::aws_sso_notice("));
    }

    /// Only the signed-out branch reads the language: the other deny branches
    /// stay free of DB reads.
    #[test]
    fn only_a_signed_out_session_reads_the_language() {
        let src = broker_src();
        for (head, branch) in [
            ("async fn azure_resolve_error_deny(", "if err == token::AZURE_LOGIN_REQUIRED"),
            ("async fn aws_resolve_error_deny(", "if err == token::AWS_SSO_LOGIN_REQUIRED"),
        ] {
            let start = src.find(head).unwrap_or_else(|| panic!("{head} not found"));
            let body = &src[start..];
            let body = &body[..body.find("\n}\n").expect("end of fn")];
            assert_eq!(body.matches("app_language(").count(), 1, "{head} reads the language once");
            let branch_at = body.find(branch).unwrap_or_else(|| panic!("{branch} not found"));
            assert!(body.find("app_language(").unwrap() > branch_at, "{head} reads it inside the signed-out branch");
        }
    }
}
