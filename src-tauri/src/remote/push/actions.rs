//! The Controller's Web Push actions (`push_*`). Reached only through
//! [`crate::remote::handler::handle`], after the allow-list, the rate limit
//! and the negotiated `push` flag; the Web Push switch is checked here
//! ([`permitted`]). Every outcome is audited exactly once, except
//! an accepted `push_visibility`: it fires on every app switch and changes
//! nothing but whether pushes are held back.
//!
//! `push_test` waits on a push service (up to the send timeout), so it runs
//! on its own task and is acknowledged when the send finishes — the room's
//! command loop never waits on it.

use super::{send, store};
use crate::remote::command::RejectReason;
use crate::remote::handler::{accept, command_ack, reject, send_payload, HandlerCtx};
use crate::remote::protocol::{CmdPayload, StreamPayload};
use std::sync::Arc;
use tauri::Manager;

/// Longest device label kept.
pub const MAX_LABEL_CHARS: usize = 64;

/// A validated `push_subscribe`.
#[derive(Debug, PartialEq, Eq)]
pub struct NewSubscription {
    pub endpoint: String,
    pub p256dh: String,
    pub auth: String,
    pub label: String,
}

/// Validate a `push_subscribe`: a known push service, and keys that decode to
/// a P-256 point and a 16-byte secret.
pub fn validate_subscribe(cmd: &CmdPayload) -> Result<NewSubscription, RejectReason> {
    let endpoint = validate_endpoint(cmd)?;
    let p256dh = cmd.p256dh.as_deref().map(str::trim).unwrap_or("");
    let auth = cmd.auth.as_deref().map(str::trim).unwrap_or("");
    if super::crypto::parse_public_key(p256dh).is_none() || super::crypto::parse_auth_secret(auth).is_none() {
        return Err(RejectReason::Malformed);
    }
    Ok(NewSubscription {
        endpoint,
        p256dh: p256dh.to_string(),
        auth: auth.to_string(),
        label: clean_label(cmd.label.as_deref()),
    })
}

/// The command's endpoint, when it names a known push service.
pub fn validate_endpoint(cmd: &CmdPayload) -> Result<String, RejectReason> {
    let endpoint = cmd.endpoint.as_deref().map(str::trim).unwrap_or("");
    send::vet_endpoint(endpoint)
        .map(|_| endpoint.to_string())
        .ok_or(RejectReason::Malformed)
}

/// A printable, bounded device label.
pub fn clean_label(raw: Option<&str>) -> String {
    raw.unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_LABEL_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

/// Whether `action` may run under the Web Push switch
/// ([`crate::remote::PUSH_FEATURE`]), as stored now.
pub async fn permitted(db: &crate::db::Db, action: &str) -> bool {
    // What runs either way needs no read of the switch.
    permitted_while(action, false) || crate::features::is_on(db, crate::remote::PUSH_FEATURE).await
}

/// [`permitted`] for a given state of the switch (`push_on`); reads nothing.
/// While it is off, only what neither sends nor adds a recipient runs: removing
/// a device, and `push_visibility`, which the phone sends on a heartbeat and
/// would otherwise be refused (audited and noticed) over and over.
fn permitted_while(action: &str, push_on: bool) -> bool {
    push_on || matches!(action, "push_unsubscribe" | "push_visibility")
}

pub async fn handle(ctx: &HandlerCtx, cmd: &CmdPayload) {
    let action = cmd.action.as_str();
    let result = if !permitted(&ctx.db, action).await {
        Err(RejectReason::NotAllowed.as_str())
    } else {
        match action {
            "push_config" => config(ctx, cmd).await,
            "push_visibility" => visibility(ctx, cmd),
            "push_subscribe" => subscribe(ctx, cmd).await,
            "push_unsubscribe" => unsubscribe(ctx, cmd).await,
            "push_test" => match start_test(ctx, cmd).await {
                // Audited and acknowledged by the send task.
                Ok(()) => return,
                Err(reason) => Err(reason),
            },
            _ => Err(RejectReason::NotAllowed.as_str()),
        }
    };
    match result {
        Ok(()) => {
            if action != "push_visibility" {
                accept(ctx, action, None, None).await;
            }
            command_ack(ctx, cmd, true, None).await;
        }
        Err(reason) => {
            reject(ctx, action, None, audited_reason(reason)).await;
            command_ack(ctx, cmd, false, Some(reason)).await;
        }
    }
}

/// The audit reason for a refused push action's ack reason: a failure on the
/// Host (no push key or hub, a DB write, the push service) is not a bad request,
/// and neither is a device the Host's rules turn away (a 6th one, or one
/// removed on the desktop).
fn audited_reason(ack: &str) -> RejectReason {
    match ack {
        "not_found" => RejectReason::NotFound,
        "action_not_allowed" | "too_many_devices" | "removed_on_desktop" => RejectReason::NotAllowed,
        "push_unavailable" | "failed" | "push_failed" => RejectReason::HostFailed,
        _ => RejectReason::Malformed,
    }
}

fn hub(ctx: &HandlerCtx) -> Option<super::PushHub> {
    ctx.app.try_state::<crate::remote::RemoteState>().map(|s| s.push.clone())
}

/// Reply with the VAPID key (minted on first use) and this device's state.
async fn send_config(ctx: &HandlerCtx, endpoint: Option<&str>) -> Result<(), &'static str> {
    let key = super::vapid_key().await.map_err(|e| {
        tracing::warn!(event = "remote_push_vapid_unavailable", error = %e);
        "push_unavailable"
    })?;
    let public = super::vapid_public_key(&key);
    let subscribed = match endpoint.map(str::trim).filter(|e| !e.is_empty()) {
        Some(e) => counts_as_subscribed(store::by_endpoint(&ctx.db, e).await.as_ref(), &public),
        None => false,
    };
    send_payload(
        ctx,
        StreamPayload::PushConfig {
            vapid_public_key: public,
            subscribed,
            events: store::events(&ctx.db).await,
        },
    )
    .await;
    Ok(())
}

/// Whether the Host will notify this row: present, not removed on the
/// desktop, and made for the Host's current key.
pub fn counts_as_subscribed(row: Option<&store::Subscription>, vapid_public_key: &str) -> bool {
    row.is_some_and(|r| !r.removed && r.vapid_key == vapid_public_key)
}

async fn config(ctx: &HandlerCtx, cmd: &CmdPayload) -> Result<(), &'static str> {
    send_config(ctx, cmd.endpoint.as_deref()).await
}

fn visibility(ctx: &HandlerCtx, cmd: &CmdPayload) -> Result<(), &'static str> {
    let visible = cmd.visible.ok_or("malformed")?;
    if let Some(h) = hub(ctx) {
        h.set_visible(visible);
    }
    Ok(())
}

async fn subscribe(ctx: &HandlerCtx, cmd: &CmdPayload) -> Result<(), &'static str> {
    let sub = validate_subscribe(cmd).map_err(RejectReason::as_str)?;
    let key = super::vapid_key().await.map_err(|_| "push_unavailable")?;
    let vapid_public = super::vapid_public_key(&key);
    let now = chrono::Utc::now().to_rfc3339();
    let row = store::NewRow {
        endpoint: &sub.endpoint,
        p256dh: &sub.p256dh,
        auth: &sub.auth,
        label: &sub.label,
        vapid_key: &vapid_public,
        session_tag: &ctx.push_session_tag,
        automatic: cmd.auto == Some(true),
    };
    store::upsert(&ctx.db, row, &now)
        .await
        .map_err(|e| match e {
            store::UpsertError::TooMany => "too_many_devices",
            store::UpsertError::Removed => "removed_on_desktop",
            store::UpsertError::Db(e) => {
                tracing::warn!(event = "remote_push_subscribe_failed", error = %e);
                "failed"
            }
        })?;
    send_config(ctx, Some(&sub.endpoint)).await
}

async fn unsubscribe(ctx: &HandlerCtx, cmd: &CmdPayload) -> Result<(), &'static str> {
    // Any endpoint string may be removed (a stale one from before a vetting
    // change included); only the exact match goes.
    let endpoint = cmd.endpoint.as_deref().map(str::trim).filter(|e| !e.is_empty()).ok_or("malformed")?;
    store::remove_endpoint(&ctx.db, endpoint).await;
    send_config(ctx, Some(endpoint)).await
}

/// The ack reason for a test send's outcome (`None` = delivered).
pub fn test_failure(outcome: &send::Outcome) -> Option<&'static str> {
    match outcome {
        send::Outcome::Delivered => None,
        send::Outcome::Gone => Some("not_found"),
        send::Outcome::Unauthorized | send::Outcome::Failed(_) => Some("push_failed"),
    }
}

/// Validate a `push_test` here, then send it on its own task.
async fn start_test(ctx: &HandlerCtx, cmd: &CmdPayload) -> Result<(), &'static str> {
    let endpoint = validate_endpoint(cmd).map_err(RejectReason::as_str)?;
    let sub = store::by_endpoint(&ctx.db, &endpoint).await.filter(|s| !s.removed).ok_or("not_found")?;
    let hub = hub(ctx).ok_or("push_unavailable")?;
    let reply = Reply {
        db: ctx.db.clone(),
        session: ctx.session.clone(),
        room_id: ctx.room_id.clone(),
        out: ctx.out.clone(),
        seq: ctx.seq.clone(),
        command_id: cmd.command_id.clone(),
    };
    tokio::spawn(async move {
        let failure = test_failure(&super::send_test(&hub, &reply.db, &sub).await);
        reply.finish("push_test", failure).await;
    });
    Ok(())
}

/// What a detached task needs to answer the command that started it. Holds
/// the room it came from: if that room is gone by then, the frame goes nowhere.
struct Reply {
    db: crate::db::Db,
    session: crate::remote::room_session::RoomSession,
    room_id: String,
    out: crate::remote::outbound::OutboundTx,
    seq: Arc<crate::remote::forwarder::SeqCounter>,
    command_id: Option<String>,
}

impl Reply {
    /// Audit the outcome and send the correlated `command_ack`.
    async fn finish(&self, action: &str, failure: Option<&'static str>) {
        let (result, audited) = match failure {
            None => (crate::remote::audit::RESULT_ACCEPTED, None),
            Some(reason) => (crate::remote::audit::RESULT_REJECTED, Some(audited_reason(reason).as_str())),
        };
        crate::remote::audit::audit(&self.db, None, Some(&self.room_id), None, action, result, audited).await;
        let Some(command_id) = self.command_id.clone() else { return };
        let payload = StreamPayload::CommandAck {
            command_id,
            action: action.to_string(),
            accepted: failure.is_none(),
            reason: failure.map(str::to_string),
            run_id: None,
            item_id: None,
            path: None,
        };
        if let Some(f) = crate::remote::forwarder::seal_stream(&self.session, &self.room_id, &payload, self.seq.next()) {
            let _ = self.out.send(f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const P256DH: &str = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
    const AUTH: &str = "BTBZMqHH6r4Tts7J_aSIgg";

    fn cmd(v: serde_json::Value) -> CmdPayload {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn a_valid_subscription_passes() {
        let c = cmd(serde_json::json!({
            "action": "push_subscribe", "endpoint": " https://web.push.apple.com/QG ",
            "p256dh": P256DH, "auth": AUTH, "label": "iPhone\u{0007} · Safari"
        }));
        assert_eq!(
            validate_subscribe(&c),
            Ok(NewSubscription {
                endpoint: "https://web.push.apple.com/QG".into(),
                p256dh: P256DH.into(),
                auth: AUTH.into(),
                label: "iPhone · Safari".into(),
            })
        );
    }

    #[test]
    fn bad_subscriptions_are_refused() {
        let base = serde_json::json!({
            "action": "push_subscribe", "endpoint": "https://fcm.googleapis.com/x", "p256dh": P256DH, "auth": AUTH
        });
        for (field, value) in [
            ("endpoint", serde_json::json!("https://169.254.169.254/latest")),
            ("endpoint", serde_json::Value::Null),
            ("p256dh", serde_json::json!("BAAA")),
            ("auth", serde_json::json!("short")),
        ] {
            let mut v = base.clone();
            v[field] = value;
            assert_eq!(validate_subscribe(&cmd(v)), Err(RejectReason::Malformed), "{field}");
        }
    }

    #[test]
    fn test_send_outcomes_map_to_ack_reasons() {
        assert_eq!(test_failure(&send::Outcome::Delivered), None);
        assert_eq!(test_failure(&send::Outcome::Gone), Some("not_found"));
        assert_eq!(test_failure(&send::Outcome::Failed("http 500".into())), Some("push_failed"));
    }

    #[test]
    fn only_a_live_row_for_the_current_key_counts_as_subscribed() {
        let row = |removed: bool, key: &str| store::Subscription {
            id: "i".into(),
            endpoint: "e".into(),
            p256dh: "p".into(),
            auth: "a".into(),
            label: String::new(),
            events: Default::default(),
            created_at: "t".into(),
            last_ok_at: None,
            vapid_key: key.into(),
            session_tag: String::new(),
            removed,
            auth_failures: 0,
            last_error: None,
            last_error_at: None,
            removed_reason: None,
            removed_at: removed.then(|| "t".into()),
        };
        assert!(counts_as_subscribed(Some(&row(false, "K")), "K"));
        assert!(!counts_as_subscribed(Some(&row(false, "OLD")), "K"), "made for another key");
        assert!(!counts_as_subscribed(Some(&row(true, "K")), "K"), "removed on the desktop");
        let gone = store::Subscription { removed_reason: Some(store::REMOVED_GONE.into()), ..row(true, "K") };
        assert!(!counts_as_subscribed(Some(&gone), "K"), "removed by the Host: the phone may turn it on again");
        assert!(!counts_as_subscribed(None, "K"));
    }

    #[test]
    fn only_unsubscribing_and_visibility_run_while_web_push_is_off() {
        for action in ["push_config", "push_subscribe", "push_test", "push_unsubscribe", "push_visibility"] {
            assert!(permitted_while(action, true), "{action}");
            assert_eq!(permitted_while(action, false), matches!(action, "push_unsubscribe" | "push_visibility"), "{action}");
        }
    }

    // Web Push lives in the Remote module: the module switch, or its own, turns it off.
    #[tokio::test]
    async fn web_push_follows_the_remote_module() {
        use crate::commands::settings::set_setting;
        for (module, push, push_on) in [("false", "true", false), ("true", "false", false), ("true", "true", true)] {
            let db = store::tests::mem_db().await;
            set_setting(&db, "feature.remote", module).await.unwrap();
            set_setting(&db, "feature.remote.web_push", push).await.unwrap();
            for action in ["push_config", "push_subscribe", "push_test"] {
                assert_eq!(permitted(&db, action).await, push_on, "{action}: module {module}, push {push}");
            }
            for action in ["push_unsubscribe", "push_visibility"] {
                assert!(permitted(&db, action).await, "{action}: module {module}, push {push}");
            }
        }
    }

    #[test]
    fn host_side_push_failures_audit_as_host_failed() {
        for (ack, audited) in [
            ("not_found", RejectReason::NotFound),
            ("action_not_allowed", RejectReason::NotAllowed),
            ("too_many_devices", RejectReason::NotAllowed),
            ("removed_on_desktop", RejectReason::NotAllowed),
            ("push_unavailable", RejectReason::HostFailed),
            ("failed", RejectReason::HostFailed),
            ("push_failed", RejectReason::HostFailed),
            ("malformed", RejectReason::Malformed),
            ("zzz", RejectReason::Malformed),
        ] {
            assert_eq!(audited_reason(ack), audited, "{ack}");
        }
        // Both audit sites go through it (handle and the push_test reply).
        let src = include_str!("actions.rs").replace("\r\n", "\n");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        assert_eq!(code.matches("audited_reason(").count(), 3, "fn + handle + finish");
        assert!(!code.contains("RejectReason::Malformed.as_str()"));
    }

    #[test]
    fn labels_are_bounded() {
        assert_eq!(clean_label(Some(&"x".repeat(200))).chars().count(), MAX_LABEL_CHARS);
        assert_eq!(clean_label(None), "");
    }
}
