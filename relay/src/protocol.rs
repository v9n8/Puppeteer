//! Wire protocol seen by the relay (SRS §5).
//!
//! The relay only ever reads the frame type `t` and the routing key `room_id`.
//! The `cipher` field is opaque: it is NEVER parsed and NEVER logged (SEC-006 /
//! NFR-005). Business payloads are E2E-encrypted between Host and Controller.

use serde::{Deserialize, Serialize};

/// Longest `room_id` / `pair_code` / `device_id` the relay accepts. Real ones
/// are a few dozen bytes; anything larger is refused before it is stored or
/// echoed, so a single unauthenticated frame cannot make the relay hold or
/// send back megabytes.
pub const MAX_ID_BYTES: usize = 128;

/// Frame type discriminator carried in the envelope's `t` field (SRS §5.1/§5.3).
///
/// Control frames drive the room lifecycle; the `Stream`, `PermissionRequest`
/// and `Cmd` variants carry an opaque `cipher` that is forwarded verbatim.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameType {
    // Control frames (relay endpoints).
    RegisterHost,
    Join,
    RoomReady,
    PeerLeft,
    Revoke,
    Error,
    /// Host announces a fresh `pair_code` awaiting a Controller.
    /// Not in the SRS §5.3 table but required so the relay can hold the
    /// pending-pair state on the Host's behalf (see dev artifact for rationale).
    CreatePair,
    /// Legacy: peers used to signal handshake completion to drive a room state
    /// machine. Rooms now route as soon as they exist; accepted and ignored.
    HandshakeDone,
    /// Legacy: older Controllers try to re-attach with a resume token. The relay
    /// always answers `resume_invalid`, which makes them `join` again.
    Resume,
    /// Application-level heartbeat (either peer → relay). Carries no payload; it
    /// proves the sender is alive (liveness) and the relay echoes it back so
    /// BOTH directions stay warm through idle-killing proxies. Needed
    /// because a browser cannot originate WS ping frames and a finished run stops
    /// all other traffic, so the socket would otherwise be reaped when idle.
    Keepalive,

    // Data frames (opaque cipher, forwarded by room_id).
    Stream,
    PermissionRequest,
    Cmd,
    Control,
}

/// The outermost envelope the relay can observe (SRS §5.1).
///
/// Deserialized with `#[serde(default)]` on optional fields so a malformed or
/// partial frame degrades to a routable/typed error rather than a panic.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    /// Frame type — the only routing/dispatch discriminator besides `room_id`.
    pub t: FrameType,

    /// Routing key. Empty for pre-room control frames (register_host/join/create_pair).
    #[serde(default)]
    pub room_id: String,

    /// Monotonic sequence for loss/duplication detection (SRS §5.1). Optional.
    #[serde(default)]
    pub seq: Option<u64>,

    /// Opaque E2E-encrypted business payload. Relay never decodes or logs this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cipher: Option<String>,

    // ---- control-frame-only fields (present only on control frames) ----
    /// `register_host`: device identifier (metadata only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,

    /// `register_host`: shared secret to authenticate the Host.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_token: Option<String>,

    /// `create_pair` / `join`: one-time pairing code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_code: Option<String>,

    /// `create_pair`: legacy flag. Every listen now lives as long as the Host's
    /// connection, so it is accepted and ignored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub persistent: Option<bool>,

    /// `resume` (legacy Controller → relay): ignored; always `resume_invalid`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_token: Option<String>,

    /// `create_pair` / `revoke` (Host → relay) and `room_ready` (relay → Host):
    /// which listen slot the code belongs to. Absent = the session slot;
    /// `"login"` = password login.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,

    /// `error`: machine-readable error code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,

    /// Register ack (relay → Host): hex nonce of this connection, which the
    /// Host signs to prove its login identity in `create_pair`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub challenge: Option<String>,

    /// `create_pair`: hex Ed25519 public key of the Host's login identity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_key: Option<String>,

    /// `create_pair`: hex signature by `host_key` over this connection's
    /// challenge, the slot and the code (`identity::listen_message`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_sig: Option<String>,

    /// `error`: human-readable message (no secrets, no cipher).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl Envelope {
    /// Whether any routing/identity field is longer than [`MAX_ID_BYTES`].
    pub fn has_oversized_id(&self) -> bool {
        self.room_id.len() > MAX_ID_BYTES
            || self.pair_code.as_deref().is_some_and(|p| p.len() > MAX_ID_BYTES)
            || self.device_id.as_deref().is_some_and(|d| d.len() > MAX_ID_BYTES)
            || self.host_key.as_deref().is_some_and(|k| k.len() > MAX_ID_BYTES)
            || self.host_sig.as_deref().is_some_and(|k| k.len() > MAX_ID_BYTES)
    }

    /// Rough serialized size, for the outbound byte budget. Only the
    /// variable-length fields matter; the JSON scaffolding is small and fixed.
    pub fn approx_len(&self) -> usize {
        let opt = [
            &self.cipher,
            &self.device_id,
            &self.auth_token,
            &self.pair_code,
            &self.resume_token,
            &self.slot,
            &self.code,
            &self.message,
            &self.challenge,
            &self.host_key,
            &self.host_sig,
        ];
        64 + self.room_id.len() + opt.iter().filter_map(|f| f.as_deref()).map(str::len).sum::<usize>()
    }

    /// Build an `error` control frame (relay → sender).
    pub fn error(code: ErrorCode, message: impl Into<String>) -> Self {
        let mut e = Self::bare(FrameType::Error, String::new());
        e.code = Some(code.as_str().to_string());
        e.message = Some(message.into());
        e
    }

    /// A frame of type `t` for `room_id` with every optional field unset.
    fn bare(t: FrameType, room_id: String) -> Self {
        Envelope {
            t,
            room_id,
            seq: None,
            cipher: None,
            device_id: None,
            auth_token: None,
            pair_code: None,
            persistent: None,
            resume_token: None,
            slot: None,
            code: None,
            message: None,
            challenge: None,
            host_key: None,
            host_sig: None,
        }
    }

    /// Build a `room_ready` control frame carrying the assigned `room_id`.
    pub fn room_ready(room_id: impl Into<String>) -> Self {
        Self::bare(FrameType::RoomReady, room_id.into())
    }

    /// Ack for `create_pair` (relay → Host): the Host now listens on its code.
    /// Carries the room id the next join will get and `code: "armed"` so the
    /// Host can tell it apart from a real join's `room_ready`.
    pub fn room_armed(room_id: impl Into<String>) -> Self {
        let mut e = Self::room_ready(room_id);
        e.code = Some("armed".to_string());
        e
    }

    /// Build a `peer_left` control frame for the surviving peer.
    pub fn peer_left(room_id: impl Into<String>) -> Self {
        Self::bare(FrameType::PeerLeft, room_id.into())
    }

    /// Build a `keepalive` heartbeat frame for `room_id` (empty for a pre-room
    /// socket-warming beat). The relay echoes this back to the sender.
    pub fn keepalive(room_id: impl Into<String>) -> Self {
        Self::bare(FrameType::Keepalive, room_id.into())
    }

    /// Ack for a control frame that has no dedicated response type.
    pub fn control_ack(room_id: impl Into<String>) -> Self {
        let mut e = Self::bare(FrameType::Control, room_id.into());
        e.code = Some("ok".to_string());
        e
    }
}

/// Stable, machine-readable error codes returned in `error` frames.
#[derive(Debug, Clone, Copy)]
pub enum ErrorCode {
    /// Authentication of the Host failed (bad `auth_token`).
    AuthFailed,
    /// The frame was malformed or of an unexpected type for the current state.
    BadRequest,
    /// `pair_code` unknown, already used, or expired (SRS §6.2 EXPIRED).
    PairInvalid,
    /// The room already has its single allowed Controller (MAX_CONTROLLER=1).
    RoomFull,
    /// No such room / room already CLOSED.
    RoomNotFound,
    /// `resume` is no longer supported; the Controller should `join` instead.
    /// Kept so older Controllers fall back to a fresh join.
    ResumeInvalid,
    /// A newer Controller joined the same code and replaced this one.
    Superseded,
    /// A control frame is not permitted for this connection role.
    Forbidden,
    /// Too many frames in the rate-limit window.
    RateLimited,
    /// `create_pair` on a code bound to another Host login identity. Outside
    /// the Host's redial list on purpose: retrying cannot help.
    CodeTaken,
}

impl ErrorCode {
    /// Wire string for the error code.
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::AuthFailed => "auth_failed",
            ErrorCode::BadRequest => "bad_request",
            ErrorCode::PairInvalid => "pair_invalid",
            ErrorCode::RoomFull => "room_full",
            ErrorCode::RoomNotFound => "room_not_found",
            ErrorCode::ResumeInvalid => "resume_invalid",
            ErrorCode::Superseded => "superseded",
            ErrorCode::Forbidden => "forbidden",
            ErrorCode::RateLimited => "rate_limited",
            ErrorCode::CodeTaken => "code_taken",
        }
    }
}
