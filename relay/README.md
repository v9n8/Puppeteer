# Puppeteer Remote Control Relay

WebSocket bridge for Puppeteer's Remote Control feature (SRS-RC-C1, **Unit U1**).

The relay bridges a **Host** (Puppeteer on the dev machine) and a single
**Controller** (phone/other PC) by `room_id`. It **never** decrypts, stores, or
logs the business payload — it forwards the opaque `cipher` field verbatim.
Both peers connect *outbound* to the relay, so
NAT/firewalls are never an obstacle.

This is a standalone Rust crate. It is **not** part of the Tauri Cargo
workspace and has no dependency on `src-tauri/`.

## Topology B (the only supported deployment)

```
[Puppeteer Host] --outbound WSS--> nginx/apache (TLS :443) --proxy--> relay 127.0.0.1:8787 <--outbound WSS-- [Controller]
```

The relay binds **localhost only**. TLS is terminated by the reverse proxy
already running on the VPS. The relay never holds a
certificate and never opens a public port.

## Quick install (Docker)

`deploy/docker/` runs the relay and the web controller with one command:
Docker Compose builds both, and Caddy gets the HTTPS certificate by itself.

```bash
git clone --depth 1 https://github.com/v9n8/Puppeteer.git
cd Puppeteer/relay/deploy/docker
./install.sh --email you@example.com relay.example.com
```

It prints the Relay URL and the token. Steps, upgrade, uninstall and group use:
[docs/user/remote-relay.md](../docs/user/remote-relay.md). Here Caddy terminates
TLS and the relay listens on `0.0.0.0:8787` inside the compose network only (no
published port), so it still never opens a public port. Caddy has no per-IP
connection limit: `RELAY_MEM_LIMIT` caps the relay instead (see
[Message size limit and memory](#message-size-limit-and-memory)).

## Protocol (summary — full spec: `docs/srs-remote-control-relay.md` §5)

Outermost envelope the relay can see:

```jsonc
{ "t": "stream|permission_request|cmd|join|register_host|control|...",
  "room_id": "rm_...",   // relay routes on this only
  "seq": 1234,           // loss/dup detection (metadata; never blocking)
  "cipher": "<base64>"   // opaque E2E payload — relay forwards, never reads
}
```

Control frames handled by the relay:

| `t`              | Direction        | Purpose |
|------------------|------------------|---------|
| `register_host`  | Host → Relay     | Authenticate with `auth_token`; hold long-lived. Acked with `control{code:"ok", challenge}`: a per-connection random hex nonce for the identity proof. |
| `create_pair`    | Host → Relay     | Listen on a rendezvous `pair_code` until this connection closes (a new code replaces the old one in the same `slot`). Acked with `room_ready{code:"armed"}`. Optional `slot`: absent = the session, `"login"` = password login (well-known code `puppeteer-login-v1`). Optional `host_key` + `host_sig`: the Host's Ed25519 login identity and its signature over this connection's `challenge`, the slot and the code; a valid proof binds the code to that key (see the model). Refused with `error{code_taken, slot}` when the code is bound to another identity. |
| `join`           | Controller → Relay | Join the Host listening on `pair_code`. A newer join replaces the previous Controller (`error{superseded}` to the old one). |
| `room_ready`     | Relay → both     | Room opened, carries `room_id`. |
| `peer_left`      | Relay → survivor | The other peer left / was cut. Re-join. |
| `revoke`         | Host → Relay     | Close a room; empty `room_id` = stop listening in `slot` (default: the session) and close its room. |
| `keepalive`      | either → Relay   | Echoed back; keeps idle proxies from reaping the socket. |
| `error`          | Relay → sender   | `{ code, message }` — auth/routing error. `code_taken` (with the refused `slot`) is not retried by the Host. |

Model (deliberately minimal — reconnect = re-join):

- Rooms route as soon as they exist; authentication is end-to-end (OTP /
  session token between Host and Controller), not a relay state.
- One room per code, newest join wins — a phone that reconnects on a fresh
  socket while its old one is half-open is never refused.
- Liveness is per **connection** and is the relay's only timeout: it pings
  every `RELAY_PING_INTERVAL_SECS` (browsers answer natively, even in a
  background tab) and closes any connection that delivers no bytes for
  `RELAY_PEER_LIVENESS_TIMEOUT_SECS`. Closing a connection drops its listen and
  room, so nothing outlives a dead peer.
- Legacy `resume` → `error{resume_invalid}`; legacy `handshake_done` → ignored.
- Password login: while a master password is set, the Host also listens in the
  `login` slot. The Controller joins it with only the password; the E2E key is
  derived from the password (PBKDF2 → BLAKE2b), the Host rate limits wrong
  attempts and answers a correct one with a full session link + token. The
  relay just routes; `room_ready` to the Host carries `slot` so it can tell.
- Code bindings: a Host that proves its login identity in `create_pair` binds
  the code to that key. While bound, only a connection proving the same key may
  listen on it (a stale socket of the same Host is taken over, as before);
  another key, or a Host with no proof (an older app), gets `code_taken` and
  the holder keeps the code. A binding lives in memory only and outlives the
  listen for `RELAY_BINDING_TTL_SECS`, counted from when the code stopped being
  listened on. At most `RELAY_MAX_BINDINGS` bindings (16 per identity); when
  full, new bindings are refused, never evicted. Hosts with no proof still take
  over each other on unbound codes, as before.

## Trust

- The relay host serves `controller.html` and its scripts. Whoever controls
  that host can change the page and read everything typed into it: the session
  link, the OTP and the master password. Trust the relay host before you use
  the web controller.
- End-to-end encryption protects payloads from the relay **process**
  (it routes ciphertext it cannot open). It does not protect against whoever
  serves the page.
- The desktop "Control another Puppeteer" sign-in runs the app's own bundled
  code, not a page from the relay, and pins the Host's login identity.
- A pin protects only after the first sign-in or pairing in that browser or
  app (trust on first use). The first password sign-in from a fresh browser can
  still be fooled by a Host squatting the code or by a malicious relay; only a
  PAKE would close that.
- Bindings live in memory: a relay restart or the TTL frees a code. A pinned
  controller still refuses an offer that is not signed by the Host it pinned.
- The first Host that proves an identity on a free code keeps it. A co-tenant
  holding `RELAY_HOST_TOKEN` that wins that race (for example right after a
  relay restart, before the owner's Host reconnects) blocks the name while it
  holds it and for the TTL afterwards. The owner sees "password sign-in is
  unavailable" in Settings and has to pick another device name.
- A pin from a password sign-in is kept only for the login code that sign-in
  used and only for the identity that signed the offer. A pin learned after a
  link + OTP (or token) pairing is taken as the Host sends it, since that path
  does not know the Host's login code: pairing with a hostile Host can repin a
  login code on that relay for this browser.

## Configuration (environment)

| Variable | Required | Default | Meaning |
|---|---|---|---|
| `RELAY_HOST_TOKEN` | **yes** | — | Shared secret for `register_host`. Relay refuses to start if unset. |
| `RELAY_BIND` | no | `127.0.0.1:8787` | Bind address (keep it localhost). |
| `RELAY_RATE_LIMIT_MAX` | no | `60` | Anti-flood for control frames (register/create_pair/join/…) per window. Data frames and keepalives are not limited. |
| `RELAY_RATE_LIMIT_WINDOW_SECS` | no | `10` | Rate-limit window. |
| `RELAY_PING_INTERVAL_SECS` | no | `15` | WebSocket ping cadence to every connection. |
| `RELAY_PEER_LIVENESS_TIMEOUT_SECS` | no | `45` | Close a connection that sent no bytes (frames, pongs) for this long. |
| `RELAY_MAX_ROOMS` | no | `256` | Ceiling on listeners + rooms. Everything dies with its connection; this only guards against a misbehaving Host. |
| `RELAY_BINDING_TTL_SECS` | no | `2592000` | How long a code stays bound to a Host login identity after that Host stopped listening on it (30 days). Memory only. |
| `RELAY_MAX_BINDINGS` | no | `4096` | Ceiling on code bindings. When full, new bindings are refused (the listen still works, unbound). |
| `RELAY_MAX_MESSAGE_BYTES` | no | `33554432` | Largest WebSocket message accepted (32 MiB), on every connection including unauthenticated ones (see [Message size limit and memory](#message-size-limit-and-memory)). Must stay above the worst legitimate frame: a 10 MiB image base64'd into the payload and then again into the ciphertext lands near 18 MiB. |
| `RUST_LOG` | no | `info` | Log level (metadata only; payloads never logged). |

No secret is ever hardcoded or committed.

## Message size limit and memory

`RELAY_MAX_MESSAGE_BYTES` (default 32 MiB) is set on every WebSocket when it is
accepted, before the relay knows who is on the other end. So a connection that
has not authenticated can still send one message up to that size, and the relay
buffers it: about three copies at peak (the read buffer, the message text, the
parsed frame), and the read buffer stays allocated while the socket is open.

Budget: `MemoryMax >= limit_conn x 3 x RELAY_MAX_MESSAGE_BYTES + base`.

With the deploy samples: `4 x 3 x 32 MiB = 384 MiB`, plus about 128 MiB base
= `512M` (`deploy/relay.service`, `deploy/nginx-relay.conf.example`,
`deploy/relay.env.example`). Change one number and recompute the others.

What this does not cover:

- `limit_conn` is per IP. Many IPs can still make the relay hit `MemoryMax`;
  systemd then kills it, every room drops and every code binding is lost (they
  live in memory only). Nothing in the samples stops that.
- The full fix is to give a connection with no role only small messages and send
  images in several frames. That changes the Host and Controller protocol and
  must stay compatible with older controllers, so it is not done yet.
- Until then, keep the relay URL private, and lower `RELAY_MAX_MESSAGE_BYTES`
  if no phone sends images (~18 MiB is the floor for one 10 MiB image in a message; leave headroom if
  phones attach several images in one turn).

## Build

```bash
cargo build --release        # -> target/release/puppeteer-relay (single static-friendly binary)
cargo test                   # unit + real in-process WebSocket integration tests
cargo clippy --all-targets -- -D warnings
```

### Fully static binary (musl) for the VPS

Deploy needs only **one binary + a systemd unit** — no runtime installed on the
VPS. For a self-contained, portable Linux binary, build against musl:

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --release --target x86_64-unknown-linux-musl
# -> target/x86_64-unknown-linux-musl/release/puppeteer-relay
```

Or without a local musl toolchain:

```bash
docker run --rm -v "$PWD":/home/rust/src messense/rust-musl-cross:x86_64-musl cargo build --release
```

(The default glibc build also works if the VPS glibc matches; musl removes that
coupling. The crate has no C runtime dependencies of its own.)

## Deploy (Topology B)

Files in `deploy/`:

- `relay.service` — systemd unit: unprivileged user, `Restart=always`
  (recover <=10s), `MemoryMax=512M`, and sandboxing.
- `relay.env.example` — copy to `/etc/puppeteer-relay.env`, set `RELAY_HOST_TOKEN`,
  `chmod 0640`. **Never commit the real file.**
- `nginx-relay.conf.example` — WSS reverse proxy with `Upgrade`/`Connection`
  headers and long read timeout (INT-002), plus a `location /` block that serves
  the web controller's static files with `Content-Security-Policy` (same as the
  `<meta>` in `controller.html`, plus `frame-ancestors 'none'`),
  `X-Content-Type-Options: nosniff` and `Referrer-Policy: no-referrer`.

```bash
# On the VPS:
sudo useradd --system --no-create-home --shell /usr/sbin/nologin puppeteerrelay
sudo install -m 0755 puppeteer-relay /usr/local/bin/puppeteer-relay
sudo install -m 0640 -o puppeteerrelay -g puppeteerrelay relay.env /etc/puppeteer-relay.env  # edit token first
sudo cp deploy/relay.service /etc/systemd/system/puppeteer-relay.service
sudo systemctl daemon-reload && sudo systemctl enable --now puppeteer-relay
sudo mkdir -p /var/www/puppeteer-controller && sudo cp -r dist/. /var/www/puppeteer-controller/   # dist/ from pnpm build:vite
# then wire the nginx subdomain (see nginx-relay.conf.example) and reload nginx
```

## Scope note (Unit U1)

This crate implements the relay only: the WSS server, control frames, room
lifecycle, `room_id` routing of opaque envelopes, auth, pairing TTL,
`MAX_CONTROLLER=1`, revoke, coarse rate-limit, and structured logging.

E2E crypto (U2), the Host agent (U3), and the Controller web client (U4) live
elsewhere. The relay is deliberately payload-agnostic.
