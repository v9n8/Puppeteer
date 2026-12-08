//! Password login: reach the Host from the bare controller page with only the
//! owner's master password — for when the session link is lost.
//!
//! While a master password is set, the agent also listens on the well-known
//! [`LOGIN_CODE`] in the relay's `login` slot. A Controller joins it, both sides
//! run the usual X25519 handshake, and the E2E key is
//! `derive_effective_psk(LOGIN_LINK_SECRET, hex(PBKDF2(password)))` — so only a
//! peer that knows the password can open or produce a frame. The first frame
//! that opens proves the password; the Host answers with a `login_granted`
//! carrying a normal session link + token, and the Controller continues on the
//! regular session path (fingerprint pinned from then on).
//!
//! The PBKDF2 salt is this Host's own ([`login_salt`], 16 random bytes kept in
//! the `remote_login_salt` setting) and travels in the login slot's `hs_offer`,
//! so one table of guesses no longer fits every Host. The salt is public; it
//! does not stop an offline guess against one captured frame. A controller page
//! that predates the per-Host salt ignores it and stretches with the old shared
//! salt; the Host accepts that PSK as a second try ([`open_login`]) only when
//! the owner opted in ([`LEGACY_SETTING`] = `"true"`). Otherwise such a frame
//! is refused like a wrong password, and audited apart. The offer is signed by
//! the Host's login identity (`login_identity`), so a controller that pinned it
//! refuses an offer whose salt was stripped or swapped.
//!
//! Brute force is bounded at the Host by [`FailureLimiter`]: a controller key
//! gets [`MAX_FAILURES`] wrong passwords per [`FAILURE_WINDOW`], and every
//! failure past the first few (from any key) adds a doubling global backoff
//! capped at [`BACKOFF_CAP`] (one hour), so a stranger gets at most a few dozen
//! guesses a day. The owner is notified past [`ALERT_AFTER`] failures in a row
//! (`login_flow`). PBKDF2 makes an offline guess against a captured frame
//! expensive.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use remote_e2e::derive_effective_psk;

use crate::db::Db;

/// Rendezvous code of the password-login slot. Public by design: knowing it
/// only lets a peer *try* a password, which the Host rate limits.
pub const LOGIN_CODE: &str = "puppeteer-login-v1";
/// Longest accepted device alias.
pub const MAX_ALIAS_LEN: usize = 32;

/// Whether `alias` is a valid device alias: `[a-z0-9-]{0,32}` (empty = none).
pub fn valid_alias(alias: &str) -> bool {
    alias.len() <= MAX_ALIAS_LEN
        && alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The login rendezvous code for this device: [`LOGIN_CODE`], or
/// `LOGIN_CODE/<alias>` when the owner named it, so hosts sharing a relay (and
/// possibly a master password) each get their own login slot. Must match
/// `loginCodeFor` in `src/lib/remoteLogin.ts`.
pub fn login_code(alias: Option<&str>) -> String {
    match alias.filter(|a| !a.is_empty()) {
        Some(a) => format!("{LOGIN_CODE}/{a}"),
        None => LOGIN_CODE.to_string(),
    }
}

/// Relay listen slot for the login code.
pub const LOGIN_SLOT: &str = "login";
/// Public stand-in for the link secret in the login KDF (hex of
/// `"puppeteer remote login v1 pubkey"`). Must match the controller.
pub const LOGIN_LINK_SECRET: &str = "7075707065746565722072656d6f7465206c6f67696e207631207075626b6579";
/// The PBKDF2-HMAC-SHA256 salt every Host shared before per-Host salts. Must
/// match the controller.
const LEGACY_SALT: &[u8] = b"puppeteer-remote-login-v1";
pub const PBKDF2_ROUNDS: u32 = 210_000;
/// Setting holding this Host's own salt (hex). Local-only: a remote desktop may
/// not set `remote_*` keys, and it is not a portable setting, so a backup never
/// copies one machine's salt to another.
pub const SALT_SETTING: &str = "remote_login_salt";
const SALT_BYTES: usize = 16;
/// Setting: `"true"` while the owner still accepts the legacy shared salt (for
/// an old cached controller page); anything else, no row included, refuses it.
/// Only the Settings switch writes it. Local-only and not portable, like
/// [`SALT_SETTING`], so a remote desktop cannot turn it on.
pub const LEGACY_SETTING: &str = "remote_login_legacy_salt";

/// Wrong passwords one controller key may try per window before it is refused.
pub const MAX_FAILURES: usize = 5;
pub const FAILURE_WINDOW: Duration = Duration::from_secs(300);
/// Failures in a row (any key) that add no global backoff; each later one
/// doubles it from [`BACKOFF_BASE`] up to [`BACKOFF_CAP`].
const BACKOFF_FREE: u32 = 5;
const BACKOFF_BASE: Duration = Duration::from_secs(1);
pub const BACKOFF_CAP: Duration = Duration::from_secs(3600);
/// Quiet time after which the streak starts over. Longer than the cap on
/// purpose: a reset as short as the backoff would hand the free attempts back
/// every hour.
pub const STREAK_QUIET_RESET: Duration = Duration::from_secs(24 * 3600);
/// Failures in a row before the owner is notified, then at most once per
/// [`ALERT_EVERY`] while they go on.
pub const ALERT_AFTER: u32 = 10;
pub const ALERT_EVERY: Duration = Duration::from_secs(3600);

/// Stretched password → hex, the `secret2` fed to the login KDF.
fn stretch(password: &str, salt: &[u8]) -> String {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, PBKDF2_ROUNDS, &mut out);
    crate::remote::pairing_hex(&out)
}

/// The login PSK for `password` under `salt`. PBKDF2 is deliberately slow, so
/// the last two results are kept (this Host's salt and the legacy one, both
/// tried for the same password); they only change when the owner sets a new
/// password. Run it off the async runtime.
pub fn login_psk(password: &str, salt: &[u8]) -> [u8; 32] {
    type Entry = (String, Vec<u8>, [u8; 32]);
    static CACHE: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
    if let Ok(cache) = CACHE.lock() {
        if let Some((_, _, psk)) = cache.iter().find(|(pw, s, _)| pw == password && s == salt) {
            return *psk;
        }
    }
    let psk = derive_effective_psk(LOGIN_LINK_SECRET, &stretch(password, salt));
    if let Ok(mut cache) = CACHE.lock() {
        if cache.len() >= 2 {
            cache.remove(0);
        }
        cache.push((password.to_string(), salt.to_vec(), psk));
    }
    psk
}

fn parse_salt(hex: &str) -> Option<Vec<u8>> {
    crate::remote::pairing_unhex(hex).filter(|b| b.len() == SALT_BYTES)
}

/// This Host's login salt as stored, without making one (for the Settings UI).
pub async fn stored_salt(db: &Db) -> Option<Vec<u8>> {
    crate::remote::get_setting(db, SALT_SETTING).await.as_deref().and_then(parse_salt)
}

/// This Host's login salt, made on first use (the first login offer after a
/// master password is set, also on a Host that had one before this salt
/// existed). `None` when the setting cannot be read or holds something that is
/// not a salt: logins then use the legacy salt only, and the value is left as
/// is for the owner to look at.
pub async fn login_salt(db: &Db) -> Option<Vec<u8>> {
    if let Some(hex) = crate::remote::get_setting(db, SALT_SETTING).await {
        let salt = parse_salt(&hex);
        if salt.is_none() {
            tracing::warn!(event = "remote_login_salt_unreadable");
        }
        return salt;
    }
    let mut fresh = [0u8; SALT_BYTES];
    rand::RngCore::fill_bytes(&mut rand::thread_rng(), &mut fresh);
    // Two offers racing on a new Host keep the first salt written.
    sqlx::query("INSERT OR IGNORE INTO settings (key, value) VALUES (?, ?)")
        .bind(SALT_SETTING)
        .bind(crate::remote::pairing_hex(&fresh))
        .execute(db)
        .await
        .map_err(|e| tracing::warn!(event = "remote_login_salt_not_saved", error = %e))
        .ok()?;
    let salt = stored_salt(db).await;
    if salt.is_none() {
        // A blank row reads as missing, and `INSERT OR IGNORE` keeps it.
        tracing::warn!(event = "remote_login_salt_unreadable");
    }
    salt
}

/// Whether logins still accept the legacy shared salt (see [`LEGACY_SETTING`]).
pub async fn legacy_salt_accepted(db: &Db) -> bool {
    crate::remote::get_setting(db, LEGACY_SETTING).await.as_deref() == Some("true")
}

/// The salts a login frame is tried under, in order. Without a usable Host
/// salt the legacy one is always kept: with the switch off, every password
/// would be refused (and counted as a failure).
fn login_salts(host_salt: Option<Vec<u8>>, legacy_accepted: bool) -> Vec<Vec<u8>> {
    let Some(host_salt) = host_salt else {
        if !legacy_accepted {
            tracing::warn!(event = "remote_login_legacy_kept_no_salt");
        }
        return vec![LEGACY_SALT.to_vec()];
    };
    if legacy_accepted {
        vec![host_salt, LEGACY_SALT.to_vec()]
    } else {
        vec![host_salt]
    }
}

/// Why a login frame was refused. Both count as one failure and look the same
/// on the wire; only the audit tells them apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No accepted PSK opens it: a wrong password.
    Wrong,
    /// It opens only under the legacy shared salt, which is switched off.
    LegacySalt,
}

/// Try `open` with the login PSK of `password`: under this Host's salt
/// (`host_salt`, the one its offer carried) first, then — when the owner opted
/// in — under the legacy shared salt for a controller page that predates
/// per-Host salts. The legacy PSK is only derived when the first one fails;
/// with the switch off it is still derived once, only to tell an old page
/// ([`Refusal::LegacySalt`]) from a wrong password. At most two PBKDF2 runs.
pub async fn open_login<T>(
    db: &Db,
    password: String,
    host_salt: Option<Vec<u8>>,
    mut open: impl FnMut(&[u8; 32]) -> Option<T>,
) -> Result<T, Refusal> {
    let legacy_on = legacy_salt_accepted(db).await;
    let classify_legacy = host_salt.is_some() && !legacy_on;
    for salt in login_salts(host_salt, legacy_on) {
        if let Some(opened) = open(&psk_off_runtime(&password, salt).await?) {
            return Ok(opened);
        }
    }
    if classify_legacy && open(&psk_off_runtime(&password, LEGACY_SALT.to_vec()).await?).is_some() {
        return Err(Refusal::LegacySalt);
    }
    Err(Refusal::Wrong)
}

async fn psk_off_runtime(password: &str, salt: Vec<u8>) -> Result<[u8; 32], Refusal> {
    let password = password.to_string();
    tokio::task::spawn_blocking(move || login_psk(&password, &salt)).await.map_err(|_| Refusal::Wrong)
}

/// Failed login attempts (process-wide, so re-dialing the relay does not
/// reset it).
///
/// The login code is public, so a hard global lockout lets any stranger keep
/// the owner out with one bad attempt a minute. Counting per controller key
/// alone does not slow brute force either: a key costs nothing to mint (the
/// controller makes a fresh one per attempt). So a key is refused after
/// [`MAX_FAILURES`], and the global part only spaces attempts out: past
/// [`BACKOFF_FREE`] failures in a row, the next attempt waits a doubling
/// backoff that never exceeds [`BACKOFF_CAP`] — at most one guess per cap,
/// while the owner is never kept out longer than that once the noise stops.
/// The streak ends with a successful login or after [`STREAK_QUIET_RESET`].
pub struct FailureLimiter {
    by_key: BTreeMap<Vec<u8>, VecDeque<Instant>>,
    /// Failures in a row from any key.
    streak: u32,
    last: Option<Instant>,
    /// When the owner was last notified about this streak.
    alerted: Option<Instant>,
}

impl FailureLimiter {
    pub const fn new() -> Self {
        Self {
            by_key: BTreeMap::new(),
            streak: 0,
            last: None,
            alerted: None,
        }
    }

    fn prune(&mut self, now: Instant) {
        let fresh = |t: &Instant| now.duration_since(*t) < FAILURE_WINDOW;
        self.by_key.retain(|_, failures| {
            while failures.front().is_some_and(|t| !fresh(t)) {
                failures.pop_front();
            }
            !failures.is_empty()
        });
        if self.last.is_some_and(|t| now.duration_since(t) >= STREAK_QUIET_RESET) {
            self.record_success();
        }
    }

    fn backoff(&self) -> Duration {
        match self.streak.checked_sub(BACKOFF_FREE) {
            None | Some(0) => Duration::ZERO,
            Some(n) => BACKOFF_BASE
                .saturating_mul(1u32.checked_shl(n - 1).unwrap_or(u32::MAX))
                .min(BACKOFF_CAP),
        }
    }

    /// Whether controller key `key` may try a password now.
    pub fn allow(&mut self, key: &[u8], now: Instant) -> bool {
        self.prune(now);
        if self.by_key.get(key).is_some_and(|f| f.len() >= MAX_FAILURES) {
            return false;
        }
        self.last.is_none_or(|t| now >= t + self.backoff())
    }

    /// Count a wrong password from `key`. `Some(streak)` when the owner should
    /// be notified now: at [`ALERT_AFTER`] in a row, then hourly.
    pub fn record_failure(&mut self, key: &[u8], now: Instant) -> Option<u32> {
        self.prune(now);
        self.by_key.entry(key.to_vec()).or_default().push_back(now);
        self.streak = self.streak.saturating_add(1);
        self.last = Some(now);
        let due = self.streak >= ALERT_AFTER && self.alerted.is_none_or(|t| now.duration_since(t) >= ALERT_EVERY);
        if due {
            self.alerted = Some(now);
        }
        due.then_some(self.streak)
    }

    /// A login succeeded: the streak, its backoff and its alert end.
    pub fn record_success(&mut self) {
        self.streak = 0;
        self.last = None;
        self.alerted = None;
    }
}

pub static FAILURES: Mutex<FailureLimiter> = Mutex::new(FailureLimiter::new());

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psk_is_deterministic_and_password_bound() {
        let a = login_psk("correct horse", LEGACY_SALT);
        assert_eq!(a, login_psk("correct horse", LEGACY_SALT));
        assert_ne!(a, login_psk("correct horsf", LEGACY_SALT));
    }

    /// Cross-language vector: `src/lib/__tests__/remoteLogin.test.mjs` asserts
    /// the controller derives the same bytes. The legacy salt's vector is what
    /// every controller computed before per-Host salts, so it must never change.
    #[test]
    fn psk_matches_the_controller_vector() {
        assert_eq!(
            crate::remote::pairing_hex(&login_psk("puppeteer-test-password", LEGACY_SALT)),
            LOGIN_PSK_VECTOR
        );
    }
    const LOGIN_PSK_VECTOR: &str = "95db3565ad5fad0b134b257f669773234d2750ebe9ed3350bc4c5f5715f2286b";

    /// Same vector with a Host salt of bytes `00..0f`.
    #[test]
    fn salted_psk_matches_the_controller_vector() {
        let salt: Vec<u8> = (0..16).collect();
        assert_eq!(
            crate::remote::pairing_hex(&login_psk("puppeteer-test-password", &salt)),
            SALTED_PSK_VECTOR
        );
    }
    const SALTED_PSK_VECTOR: &str = "6b04d027b5077a399a663c8ef5fe8d0dc1ee221fbc94f3feb179ca900a313a09";

    async fn test_db() -> crate::db::Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        db
    }

    /// A Host with its own salt and no switch row refuses a page that only
    /// knows the old shared salt, even with the right password, and says so
    /// apart from a wrong password (for the audit only).
    #[tokio::test]
    async fn a_controller_without_the_salt_is_refused_by_default() {
        let db = test_db().await;
        let salt = login_salt(&db).await.expect("a salt");
        assert!(!legacy_salt_accepted(&db).await, "no row means off");
        let legacy = crate::remote::pairing_unhex(LOGIN_PSK_VECTOR).unwrap();
        let opened = open_login(&db, "puppeteer-test-password".into(), Some(salt), |psk| (psk[..] == legacy[..]).then_some(())).await;
        assert_eq!(opened, Err(Refusal::LegacySalt));
    }

    /// The owner opted back in ("true", written only by the Settings switch).
    #[tokio::test]
    async fn an_explicit_opt_in_still_lets_an_old_page_in() {
        let db = test_db().await;
        let salt = login_salt(&db).await.expect("a salt");
        crate::remote::set_setting(&db, LEGACY_SETTING, "true").await.unwrap();
        assert!(legacy_salt_accepted(&db).await);
        let legacy = crate::remote::pairing_unhex(LOGIN_PSK_VECTOR).unwrap();
        let opened = open_login(&db, "puppeteer-test-password".into(), Some(salt), |psk| (psk[..] == legacy[..]).then_some(())).await;
        assert_eq!(opened, Ok(()));
    }

    #[tokio::test]
    async fn the_host_salt_is_tried_first_and_the_legacy_one_only_on_failure() {
        let db = test_db().await;
        let salt: Vec<u8> = (0..16).collect();
        let salted = login_psk("pw", &salt);
        let mut tried = Vec::new();
        let opened = open_login(&db, "pw".into(), Some(salt.clone()), |psk| {
            tried.push(*psk);
            (*psk == salted).then_some(())
        })
        .await;
        assert_eq!(opened, Ok(()));
        assert_eq!(tried, vec![salted], "the legacy PSK is not derived when the first one opens");

        // A wrong password: both tried (the legacy one only to classify),
        // nothing opens (the caller records one failure).
        let mut tried = 0;
        let opened = open_login(&db, "wrong".into(), Some(salt), |_| {
            tried += 1;
            None::<()>
        })
        .await;
        assert_eq!((opened, tried), (Err(Refusal::Wrong), 2));

        // No Host salt (unreadable setting): only the legacy one.
        let mut tried = Vec::new();
        let _ = open_login(&db, "pw".into(), None, |psk| {
            tried.push(*psk);
            None::<()>
        })
        .await;
        assert_eq!(tried, vec![login_psk("pw", LEGACY_SALT)]);
    }

    /// The switch explicitly off ("false"): a frame sealed under the legacy
    /// salt (an old controller page) is refused, after the Host salt and one
    /// classifying try under the legacy salt, so the caller counts one failure.
    #[tokio::test]
    async fn with_the_legacy_salt_off_an_old_page_is_refused() {
        let db = test_db().await;
        crate::remote::set_setting(&db, LEGACY_SETTING, "false").await.unwrap();
        assert!(!legacy_salt_accepted(&db).await);

        let salt: Vec<u8> = (0..16).collect();
        let legacy = crate::remote::pairing_unhex(LOGIN_PSK_VECTOR).unwrap();
        let mut tried = Vec::new();
        let opened = open_login(&db, "puppeteer-test-password".into(), Some(salt.clone()), |psk| {
            tried.push(*psk);
            (psk[..] == legacy[..]).then_some(())
        })
        .await;
        assert_eq!(opened, Err(Refusal::LegacySalt), "an old-salt frame is refused");
        assert_eq!(
            tried,
            vec![login_psk("puppeteer-test-password", &salt), login_psk("puppeteer-test-password", LEGACY_SALT)],
            "at most two PBKDF2 runs"
        );

        // The page that knows the Host salt still gets in.
        let salted = crate::remote::pairing_unhex(SALTED_PSK_VECTOR).unwrap();
        let opened = open_login(&db, "puppeteer-test-password".into(), Some(salt), |psk| (psk[..] == salted[..]).then_some(())).await;
        assert_eq!(opened, Ok(()));
    }

    /// No usable Host salt and the legacy one off would refuse every password:
    /// the switch is ignored then, so the owner is never locked out.
    #[tokio::test]
    async fn with_no_host_salt_the_legacy_switch_is_ignored() {
        let db = test_db().await;
        crate::remote::set_setting(&db, LEGACY_SETTING, "false").await.unwrap();
        let legacy = crate::remote::pairing_unhex(LOGIN_PSK_VECTOR).unwrap();
        let opened = open_login(&db, "puppeteer-test-password".into(), None, |psk| (psk[..] == legacy[..]).then_some(())).await;
        assert_eq!(opened, Ok(()));
    }

    /// The Settings toggle reads the salt without making one.
    #[tokio::test]
    async fn the_stored_salt_is_read_without_making_one() {
        let db = test_db().await;
        assert_eq!(stored_salt(&db).await, None);
        assert_eq!(crate::remote::get_setting(&db, SALT_SETTING).await, None, "nothing written");
        let salt = login_salt(&db).await.unwrap();
        assert_eq!(stored_salt(&db).await, Some(salt));
    }

    /// A blank row reads as missing and `INSERT OR IGNORE` keeps it: no salt
    /// (legacy only), the row left for the owner to look at.
    #[tokio::test]
    async fn a_blank_salt_row_gives_no_salt() {
        let db = test_db().await;
        crate::remote::set_setting(&db, SALT_SETTING, "").await.unwrap();
        assert_eq!(login_salt(&db).await, None);
        assert_eq!(stored_salt(&db).await, None);
    }

    #[tokio::test]
    async fn the_salt_is_made_once_per_host_and_kept() {
        let (a, b) = (test_db().await, test_db().await);
        let salt_a = login_salt(&a).await.unwrap();
        assert_eq!(salt_a.len(), SALT_BYTES);
        assert_eq!(login_salt(&a).await.unwrap(), salt_a, "kept across calls");
        assert_eq!(
            crate::remote::get_setting(&a, SALT_SETTING).await.as_deref(),
            Some(crate::remote::pairing_hex(&salt_a).as_str())
        );
        // Two Hosts, one password: different PSKs, so one guess table no longer fits both.
        let salt_b = login_salt(&b).await.unwrap();
        assert_ne!(salt_a, salt_b);
        assert_ne!(login_psk("same", &salt_a), login_psk("same", &salt_b));
    }

    #[tokio::test]
    async fn an_unreadable_salt_is_left_alone() {
        let db = test_db().await;
        crate::remote::set_setting(&db, SALT_SETTING, "not hex").await.unwrap();
        assert_eq!(login_salt(&db).await, None);
        assert_eq!(crate::remote::get_setting(&db, SALT_SETTING).await.as_deref(), Some("not hex"));
    }

    /// The salt rides only in login offers: a session offer stays byte-for-byte
    /// what it was, and an offer without the field still parses.
    #[test]
    fn the_offer_carries_the_salt_only_when_set() {
        use crate::remote::protocol::HandshakePayload;
        let offer = |login_salt| HandshakePayload::HsOffer {
            host_pub: "a".into(),
            host_fingerprint: "b".into(),
            login_salt,
            login_identity: None,
            room_nonce: None,
        };
        assert_eq!(
            serde_json::to_string(&offer(None)).unwrap(),
            r#"{"kind":"hs_offer","host_pub":"a","host_fingerprint":"b"}"#
        );
        let salted = serde_json::to_value(offer(Some("00".repeat(16)))).unwrap();
        assert_eq!(salted["login_salt"], "00".repeat(16));
        let old: HandshakePayload = serde_json::from_str(r#"{"kind":"hs_offer","host_pub":"a","host_fingerprint":"b"}"#).unwrap();
        assert!(matches!(old, HandshakePayload::HsOffer { login_salt: None, .. }));
    }

    /// The salt is this machine's own: a remote desktop cannot set it and a
    /// backup does not carry it to another machine.
    #[test]
    fn the_salt_setting_is_local_only() {
        assert!(!crate::remote::guard::remote_may_set_setting(SALT_SETTING));
        assert!(!crate::commands::settings::is_portable_setting(SALT_SETTING));
    }

    /// A remote desktop must not turn the legacy salt back on, and a backup
    /// must not carry one machine's choice to another.
    #[test]
    fn the_legacy_switch_is_local_only() {
        assert!(!crate::remote::guard::remote_may_set_setting(LEGACY_SETTING));
        assert!(!crate::commands::settings::is_portable_setting(LEGACY_SETTING));
    }

    #[test]
    fn login_code_appends_the_alias() {
        assert_eq!(login_code(None), "puppeteer-login-v1");
        assert_eq!(login_code(Some("")), "puppeteer-login-v1");
        assert_eq!(login_code(Some("mac-mini")), "puppeteer-login-v1/mac-mini");
    }

    #[test]
    fn alias_validation() {
        assert!(valid_alias(""));
        assert!(valid_alias("mac-mini-2"));
        assert!(valid_alias(&"a".repeat(MAX_ALIAS_LEN)));
        assert!(!valid_alias(&"a".repeat(MAX_ALIAS_LEN + 1)));
        assert!(!valid_alias("Mac"));
        assert!(!valid_alias("mac mini"));
        assert!(!valid_alias("mac/mini"));
        assert!(!valid_alias("máy"));
    }

    const A: &[u8] = &[0xa; 32];
    const B: &[u8] = &[0xb; 32];

    #[test]
    fn limiter_blocks_a_key_after_max_failures_then_recovers() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        for _ in 0..MAX_FAILURES {
            assert!(l.allow(A, t0));
            l.record_failure(A, t0);
        }
        assert!(!l.allow(A, t0));
        assert!(!l.allow(A, t0 + FAILURE_WINDOW - Duration::from_secs(1)));
        assert!(l.allow(A, t0 + FAILURE_WINDOW));
    }

    #[test]
    fn failures_from_a_do_not_block_b() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        for _ in 0..MAX_FAILURES {
            l.record_failure(A, t0);
        }
        assert!(!l.allow(A, t0));
        assert!(l.allow(B, t0));
    }

    /// The R-34 lockout: a stranger sending one bad attempt a minute must not
    /// keep the owner out for longer than the backoff cap.
    #[test]
    fn one_garbage_per_minute_does_not_lock_owner_out() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        let mut last = t0;
        for i in 0..20u8 {
            last = t0 + Duration::from_secs(60 * u64::from(i));
            l.record_failure(&[i; 32], last);
        }
        assert!(!l.allow(B, last + BACKOFF_CAP - Duration::from_secs(1)));
        assert!(l.allow(B, last + BACKOFF_CAP));
    }

    /// Fresh keys every 100 ms for a whole day: the doubling backoff and its
    /// one-hour cap allow at most 48 guesses (about 40: 6 free, 12 on the ramp,
    /// then one an hour).
    #[test]
    fn a_day_of_fresh_key_guessing_gets_at_most_48_attempts() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        let span = Duration::from_secs(24 * 3600);
        let mut tried = 0u32;
        let mut t = t0;
        while t < t0 + span {
            let key = tried.to_be_bytes();
            if l.allow(&key, t) {
                l.record_failure(&key, t);
                tried += 1;
            }
            t += Duration::from_millis(100);
        }
        assert!(tried <= 48, "{tried} guesses in 24 h");
        assert!(tried >= 36, "{tried} guesses in 24 h (expected about 40)");
    }

    /// At the cap, the owner waits at most one hour after the last failure.
    #[test]
    fn at_the_cap_an_attempt_an_hour_after_the_last_failure_is_allowed() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        for i in 0..40u8 {
            l.record_failure(&[i; 32], t0);
        }
        assert!(!l.allow(B, t0 + BACKOFF_CAP - Duration::from_secs(1)));
        assert!(l.allow(B, t0 + BACKOFF_CAP));
    }

    #[test]
    fn a_successful_login_ends_the_streak() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        for i in 0..12u8 {
            l.record_failure(&[i; 32], t0);
        }
        assert!(!l.allow(B, t0 + Duration::from_secs(1)));
        l.record_success();
        assert!(l.allow(B, t0 + Duration::from_secs(1)), "no backoff after a success");
        l.record_failure(B, t0 + Duration::from_secs(1));
        assert!(l.allow(A, t0 + Duration::from_secs(1)), "the next failure adds no backoff");
    }

    #[test]
    fn the_owner_is_alerted_at_ten_in_a_row_then_at_most_hourly() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        let alerts: Vec<u32> = (1..=10u32).filter_map(|i| l.record_failure(&i.to_be_bytes(), t0)).collect();
        assert_eq!(alerts, vec![10], "exactly one alert, at the 10th");
        for i in 11..=30u32 {
            let t = t0 + Duration::from_secs(u64::from(i) * 60);
            assert_eq!(l.record_failure(&i.to_be_bytes(), t), None, "failure {i} within the hour");
        }
        assert_eq!(l.record_failure(B, t0 + ALERT_EVERY), Some(31), "the next one an hour later");
        // A success clears the alert mark too.
        l.record_success();
        let again: Vec<u32> = (1..=10u32).filter_map(|i| l.record_failure(&i.to_be_bytes(), t0 + ALERT_EVERY)).collect();
        assert_eq!(again, vec![10]);
    }

    /// The streak survives quiet spells shorter than a day (so a stranger
    /// cannot win back the free attempts every hour), then starts over.
    #[test]
    fn only_a_quiet_day_clears_the_streak() {
        let mut l = FailureLimiter::new();
        let t0 = Instant::now();
        for i in 0..10u8 {
            l.record_failure(&[i; 32], t0);
        }
        let hour_later = t0 + BACKOFF_CAP;
        assert!(l.allow(B, hour_later));
        l.record_failure(B, hour_later);
        assert!(!l.allow(A, hour_later + Duration::from_secs(1)), "still in the streak after an hour");
        let day_later = hour_later + STREAK_QUIET_RESET;
        assert!(l.allow(A, day_later));
        l.record_failure(A, day_later);
        assert!(l.allow(B, day_later), "one failure after a quiet day is free again");
    }
}
