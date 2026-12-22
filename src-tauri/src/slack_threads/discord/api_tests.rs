//! The read-only client against the fake Discord: host, headers, body caps, rate limits,
//! retries, redirects and what errors / logs may hold.

use super::api::{base_allowed, wait_secs, App, DiscordApi, DiscordError, Endpoint, Me, MAX_BODY_BYTES, MAX_ERROR_BYTES};
use super::fake::{capture, FakeDiscord, Reply, TOKEN, UNIT};
use super::token::FakeToken;
use super::API_BASE;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

async fn client() -> (FakeDiscord, DiscordApi) {
    let fake = FakeDiscord::start().await;
    let api = DiscordApi::new(&fake.deps(Arc::new(FakeToken::default())), TOKEN);
    (fake, api)
}

fn me() -> Reply {
    Reply::ok(json!({ "id": "900000000000000001", "username": "bot", "bot": true }))
}

#[tokio::test]
async fn sends_bot_header_and_user_agent_only_to_the_base() {
    let (fake, mut api) = client().await;
    fake.fix("users/@me", me());
    let got: Me = api.get_json(Endpoint::Me).await.unwrap();
    assert_eq!((got.id, got.bot), (900_000_000_000_000_001, true));
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].auth.as_deref(), Some(format!("Bot {TOKEN}").as_str()));
    assert!(reqs[0].agent.as_deref().is_some_and(|a| a.starts_with("DiscordBot (")), "{:?}", reqs[0].agent);
    assert!(!reqs[0].path.contains(TOKEN), "never in the URL");
}

#[tokio::test]
async fn refuses_a_base_outside_discord_or_the_test_origin() {
    assert!(base_allowed(API_BASE, None));
    for bad in ["https://discord.com/api/v9/", "https://discord.com.evil.com/api/v10/", "http://discord.com/api/v10/", "https://evil.example/api/v10/"] {
        assert!(!base_allowed(bad, None), "{bad}");
    }
    assert!(base_allowed("http://127.0.0.1:5/api/v10/", Some("http://127.0.0.1:5")));
    assert!(!base_allowed("http://127.0.0.1:55/api/v10/", Some("http://127.0.0.1:5")), "another port");
    // A base the deps do not allow sends nothing.
    let fake = FakeDiscord::start().await;
    let mut deps = fake.deps(Arc::new(FakeToken::default()));
    deps.test_origin = None;
    let mut api = DiscordApi::new(&deps, TOKEN);
    assert!(matches!(api.get_json::<Me>(Endpoint::Me).await, Err(DiscordError::Network(_))));
    assert!(fake.requests().is_empty());
    // The default deps of a test never reach anything either.
    let mut api = DiscordApi::new(&super::DiscordDeps::default(), TOKEN);
    assert!(api.get_json::<Me>(Endpoint::Me).await.is_err());
}

#[tokio::test]
async fn waits_the_larger_of_header_and_body_retry_after() {
    let (fake, mut api) = client().await;
    fake.queue("users/@me", Reply::json(429, json!({ "retry_after": 1.5, "global": false })).header("retry-after", "2"));
    fake.fix("users/@me", me());
    api.get_json::<Me>(Endpoint::Me).await.unwrap();
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 2);
    assert!(reqs[1].at - reqs[0].at >= UNIT * 2, "{:?}", reqs[1].at - reqs[0].at);
    assert_eq!(wait_secs(Some(2.0), Some(1.5)), 2.0);
    assert_eq!(wait_secs(None, Some(0.0014)), 0.002, "ms precision, rounded up");
    assert_eq!(wait_secs(Some(1.0), Some(3.25)), 3.25);
}

#[tokio::test]
async fn four_429_end_rate_limited_after_three_retries() {
    let (fake, mut api) = client().await;
    for _ in 0..4 {
        fake.queue("users/@me", Reply::json(429, json!({ "retry_after": 0.01 })));
    }
    fake.fix("users/@me", me());
    assert_eq!(api.get_json::<Me>(Endpoint::Me).await.unwrap_err(), DiscordError::RateLimited);
    assert_eq!(fake.count("users/@me"), 4, "1 try + 3 retries");
}

#[tokio::test]
async fn retry_after_over_60s_fails_without_waiting() {
    let (fake, mut api) = client().await;
    fake.queue("users/@me", Reply::json(429, json!({ "retry_after": 120.0 })));
    fake.fix("users/@me", me());
    let started = Instant::now();
    assert_eq!(api.get_json::<Me>(Endpoint::Me).await.unwrap_err(), DiscordError::RateLimited);
    assert!(started.elapsed() < UNIT * 25, "{:?}", started.elapsed());
    assert_eq!(fake.count("users/@me"), 1);
    // The header alone over the cap is the same.
    fake.queue("users/@me", Reply::json(429, json!({})).header("retry-after", "61"));
    assert_eq!(api.get_json::<Me>(Endpoint::Me).await.unwrap_err(), DiscordError::RateLimited);
}

#[tokio::test]
async fn global_429_is_handled_the_same() {
    let (fake, mut api) = client().await;
    fake.queue("users/@me", Reply::json(429, json!({ "retry_after": 0.05, "global": true })).header("x-ratelimit-global", "true"));
    fake.fix("users/@me", me());
    api.get_json::<Me>(Endpoint::Me).await.unwrap();
    assert_eq!(fake.count("users/@me"), 2);
}

#[tokio::test]
async fn bucket_exhausted_delays_the_next_request() {
    let (fake, mut api) = client().await;
    fake.queue(
        "users/@me",
        me().header("x-ratelimit-remaining", "0").header("x-ratelimit-reset-after", "1.2"),
    );
    fake.fix("users/@me", me());
    fake.fix("applications/@me", Reply::ok(json!({ "flags": 0 })));
    api.get_json::<Me>(Endpoint::Me).await.unwrap();
    // Another route is not held back.
    api.get_json::<App>(Endpoint::App).await.unwrap();
    api.get_json::<Me>(Endpoint::Me).await.unwrap();
    let reqs = fake.requests();
    assert_eq!(reqs[1].path, "applications/@me");
    assert!(reqs[2].at - reqs[0].at >= UNIT.mul_f64(1.2), "{:?}", reqs[2].at - reqs[0].at);
}

#[tokio::test]
async fn bucket_reset_over_60s_fails_the_next_request_without_sending_it() {
    let (fake, mut api) = client().await;
    fake.queue(
        "users/@me",
        me().header("x-ratelimit-remaining", "0").header("x-ratelimit-reset-after", "61"),
    );
    fake.fix("users/@me", me());
    fake.fix("applications/@me", Reply::ok(json!({ "flags": 0 })));
    // The answer that exhausted the bucket is still read.
    api.get_json::<Me>(Endpoint::Me).await.unwrap();
    let started = Instant::now();
    assert_eq!(api.get_json::<Me>(Endpoint::Me).await.unwrap_err(), DiscordError::RateLimited);
    assert!(started.elapsed() < UNIT * 10, "no wait for a reset over 60 s");
    assert_eq!(fake.count("users/@me"), 1, "the blocked request is not sent");
    // Another route still goes.
    api.get_json::<App>(Endpoint::App).await.unwrap();
    // Once the reset has passed, the route is open again.
    tokio::time::sleep(UNIT * 62).await;
    api.get_json::<Me>(Endpoint::Me).await.unwrap();
    assert_eq!(fake.count("users/@me"), 2);
}

#[tokio::test]
async fn network_and_5xx_retry_after_1_and_3_then_fail() {
    let (fake, mut api) = client().await;
    for _ in 0..3 {
        fake.queue("users/@me", Reply::error(502, 0));
    }
    fake.fix("users/@me", me());
    assert_eq!(api.get_json::<Me>(Endpoint::Me).await.unwrap_err().code(), super::NETWORK);
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 3);
    assert!(reqs[1].at - reqs[0].at >= UNIT);
    assert!(reqs[2].at - reqs[1].at >= UNIT * 3);
    // Connection refused: the same backoff, then `discord_network`.
    let mut deps = fake.deps(Arc::new(FakeToken::default()));
    deps.api_base = "http://127.0.0.1:9/api/v10/".into();
    deps.test_origin = Some("http://127.0.0.1:9".into());
    let started = Instant::now();
    let err = DiscordApi::new(&deps, TOKEN).get_json::<Me>(Endpoint::Me).await.unwrap_err();
    assert_eq!(err, DiscordError::Network("connection failed"));
    assert!(started.elapsed() >= UNIT * 4);
}

#[tokio::test]
async fn client_errors_401_403_404_are_never_retried() {
    for (status, code, want) in [
        (401, 0, DiscordError::InvalidToken),
        (403, 50001, DiscordError::NoAccess(Some(50001))),
        (403, 50013, DiscordError::NoAccess(Some(50013))),
        (404, 10003, DiscordError::NotFound(Some(10003))),
    ] {
        let (fake, mut api) = client().await;
        fake.fix("users/@me", Reply::error(status, code));
        assert_eq!(api.get_json::<Me>(Endpoint::Me).await.unwrap_err(), want);
        assert_eq!(fake.count("users/@me"), 1, "{status}");
    }
}

#[tokio::test]
async fn success_body_over_16_mib_is_too_large() {
    let (fake, mut api) = client().await;
    fake.fix("users/@me", Reply::big(200, MAX_BODY_BYTES + 10));
    assert_eq!(api.get_json::<Value>(Endpoint::Me).await.unwrap_err(), DiscordError::TooLarge);
    assert_eq!(DiscordError::TooLarge.code(), super::TOO_LARGE);
    // Just under the cap is read.
    fake.fix("applications/@me", Reply::big(200, MAX_ERROR_BYTES * 2));
    assert!(api.get_json::<Value>(Endpoint::App).await.is_ok());
}

#[tokio::test]
async fn error_body_over_64_kib_is_too_large() {
    let (fake, mut api) = client().await;
    fake.fix("users/@me", Reply::big(403, MAX_ERROR_BYTES + 10));
    assert_eq!(api.get_json::<Value>(Endpoint::Me).await.unwrap_err(), DiscordError::TooLarge);
    fake.fix("applications/@me", Reply::big(429, MAX_ERROR_BYTES + 10));
    assert_eq!(api.get_json::<Value>(Endpoint::App).await.unwrap_err(), DiscordError::TooLarge);
}

#[tokio::test]
async fn chunked_bodies_without_a_length_stop_at_the_caps() {
    let (fake, mut api) = client().await;
    fake.fix("users/@me", Reply::chunked(200, MAX_BODY_BYTES + 10));
    assert_eq!(api.get_json::<Value>(Endpoint::Me).await.unwrap_err(), DiscordError::TooLarge);
    fake.fix("applications/@me", Reply::chunked(403, MAX_ERROR_BYTES + 10));
    assert_eq!(api.get_json::<Value>(Endpoint::App).await.unwrap_err(), DiscordError::TooLarge);
    fake.fix("users/@me/guilds?limit=200", Reply::chunked(429, MAX_ERROR_BYTES + 10));
    assert_eq!(api.get_json::<Value>(Endpoint::MyGuilds).await.unwrap_err(), DiscordError::TooLarge);
    assert_eq!(fake.count("users/@me/guilds"), 1, "a too-large 429 is not retried");
}

#[tokio::test]
async fn redirect_is_not_followed() {
    let other = FakeDiscord::start().await;
    other.fix("users/@me", me());
    let (fake, mut api) = client().await;
    fake.fix("users/@me", Reply::json(302, json!({})).header("location", &format!("{}/api/v10/users/@me", other.origin)));
    let err = api.get_json::<Me>(Endpoint::Me).await.unwrap_err();
    assert_eq!(err.code(), super::NETWORK);
    assert!(other.requests().is_empty(), "the other origin got nothing");
    assert_eq!(fake.count("users/@me"), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn errors_and_trace_logs_never_hold_the_token() {
    let cap = capture();
    let (fake, mut api) = client().await;
    let mut errors = Vec::new();
    for reply in [
        Reply::error(401, 0),
        Reply::json(403, json!({ "code": 50001, "message": TOKEN })),
        Reply::error(404, 10003),
        Reply::json(429, json!({ "retry_after": 120.0, "message": TOKEN })),
        Reply::big(200, MAX_BODY_BYTES + 1),
        Reply::json(302, json!({})).header("location", "http://127.0.0.1:9/x"),
        Reply::json(200, json!("not an object")),
    ] {
        fake.queue("users/@me", reply);
        let e = api.get_json::<Me>(Endpoint::Me).await.unwrap_err();
        errors.push(format!("{e:?} {}", e.coded()));
    }
    let mut deps = fake.deps(Arc::new(FakeToken::default()));
    deps.api_base = "http://127.0.0.1:9/api/v10/".into();
    deps.test_origin = Some("http://127.0.0.1:9".into());
    deps.wait_unit = Duration::from_millis(1);
    let e = DiscordApi::new(&deps, TOKEN).get_json::<Me>(Endpoint::Me).await.unwrap_err();
    errors.push(format!("{e:?} {}", e.coded()));
    let log = cap.lines.text();
    assert!(log.contains("discord_api_error"), "the failures are logged: {log}");
    for text in errors.iter().chain([&log]) {
        assert!(!text.contains("token-one") && !text.contains("TEST.TEST"), "{text}");
    }
}

#[tokio::test]
async fn only_get_is_possible() {
    let (fake, mut api) = client().await;
    fake.fix("users/@me", me());
    for ep in [
        Endpoint::Me,
        Endpoint::App,
        Endpoint::MyGuilds,
        Endpoint::Guild(1),
        Endpoint::Channel(2),
        Endpoint::Message { channel: 2, id: 3 },
        Endpoint::Messages { channel: 2, after: 0 },
        Endpoint::Roles(1),
        Endpoint::GuildChannels(1),
    ] {
        let _ = api.get_json::<Value>(ep).await;
    }
    let reqs = fake.requests();
    assert_eq!(reqs.len(), 9);
    assert!(reqs.iter().all(|r| r.method == "GET"), "{reqs:?}");
    assert_eq!(Endpoint::Messages { channel: 2, after: 0 }.path(), "channels/2/messages?limit=100&after=0");
}
