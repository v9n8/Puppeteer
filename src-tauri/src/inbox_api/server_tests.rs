use super::*;
use crate::commands::settings::set_setting;
use sqlx::sqlite::SqlitePoolOptions;
use std::sync::atomic::Ordering;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

struct Harness {
    base: String,
    port: u16,
    token: String,
    api: InboxApiState,
    app_data: std::path::PathBuf,
    client: reqwest::Client,
    db: Db,
    fakes: Fakes,
    shutdown: watch::Sender<bool>,
    served: tokio::task::JoinHandle<()>,
}

/// Test doubles shared by an `HttpState` and the test body.
#[derive(Clone)]
struct Fakes {
    /// Senders of "hang" translations, kept so their turns never finish.
    held: Arc<std::sync::Mutex<Vec<UnboundedSender<TurnEvent>>>>,
    /// Turn ids passed to `abandon`.
    abandoned: Arc<std::sync::Mutex<Vec<u64>>>,
    turn_seq: Arc<std::sync::atomic::AtomicU64>,
    slots: Arc<Semaphore>,
    /// Slack state on the same DB (fake token lookup, no worker).
    slack: SlackThreadsState,
    slack_tokens: crate::slack_threads::tests::Tokens,
}

impl Fakes {
    fn new(db: &Db, app_data: &std::path::Path) -> Self {
        let slack_tokens = crate::slack_threads::tests::Tokens::default();
        Fakes {
            held: Arc::default(),
            abandoned: Arc::default(),
            turn_seq: Arc::default(),
            slots: Arc::new(Semaphore::new(MAX_TRANSLATE_IN_FLIGHT)),
            slack: crate::slack_threads::tests::offline_state(db, app_data, &slack_tokens),
            slack_tokens,
        }
    }

    fn abandoned(&self) -> Vec<u64> {
        self.abandoned.lock().unwrap().clone()
    }
}

/// Fake engine keyed by the request text: `fail-submit` → submit error,
/// `engine-error` → turn error, `session-ended` → the engine's (Vietnamese)
/// session-ended error, `hang` → never answers, anything else → two chunks
/// then the full text. Turn ids count up from 1.
fn fake_translator(fakes: Fakes) -> Translator {
    Arc::new(move |text: String, lang: Option<String>| {
        let fakes = fakes.clone();
        Box::pin(async move {
            if text == "fail-submit" {
                return Err("Failed to spawn sidecar".to_string());
            }
            let turn = fakes.turn_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let (tx, rx) = unbounded_channel();
            match text.as_str() {
                "engine-error" => tx.send(TurnEvent::Error("boom".into())).unwrap(),
                "session-ended" => tx
                    .send(TurnEvent::Error(translate::ERR_SESSION_ENDED.into()))
                    .unwrap(),
                "hang" => fakes.held.lock().unwrap().push(tx),
                _ => {
                    tx.send(TurnEvent::Chunk("Xin ".into())).unwrap();
                    tx.send(TurnEvent::Chunk("chào".into())).unwrap();
                    tx.send(TurnEvent::Done("Xin chào".into())).unwrap();
                }
            }
            Ok(SubmittedTurn {
                turn,
                rx,
                target: lang.unwrap_or_else(|| "vi".to_string()),
            })
        }) as Pin<Box<dyn Future<Output = TranslateSubmit> + Send>>
    })
}

/// Fake grammar engine: `bad-json` → an answer that is not JSON, `He go`
/// → one issue; the other keywords behave like `fake_translator`.
fn fake_grammar(fakes: Fakes) -> Translator {
    let translator = fake_translator(fakes.clone());
    Arc::new(move |text: String, lang: Option<String>| {
        let answer = match text.as_str() {
            "bad-json" => Some("Sorry, I cannot help.".to_string()),
            "He go" => Some(
                json!({
                    "corrected": "He goes",
                    "issues": [{ "original": "go", "suggestion": "goes", "explanation": "ngôi thứ ba số ít" }]
                })
                .to_string(),
            ),
            _ => None,
        };
        let Some(answer) = answer else {
            return translator(text, lang);
        };
        let fakes = fakes.clone();
        Box::pin(async move {
            let turn = fakes.turn_seq.fetch_add(1, Ordering::SeqCst) + 1;
            let (tx, rx) = unbounded_channel();
            tx.send(TurnEvent::Done(format!("```json\n{answer}\n```")))
                .unwrap();
            Ok(SubmittedTurn {
                turn,
                rx,
                target: lang.unwrap_or_else(|| "vi".to_string()),
            })
        }) as Pin<Box<dyn Future<Output = TranslateSubmit> + Send>>
    })
}

fn test_state(
    db: &Db,
    api: &InboxApiState,
    fakes: &Fakes,
    translate_timeout: Duration,
    port: u16,
    shutdown: watch::Receiver<bool>,
) -> HttpState {
    let abandoned = fakes.abandoned.clone();
    HttpState {
        db: db.clone(),
        api: api.clone(),
        version: "test".into(),
        port,
        translator: fake_translator(fakes.clone()),
        grammar: fake_grammar(fakes.clone()),
        abandon: Arc::new(move |turn| abandoned.lock().unwrap().push(turn)),
        translate_slots: fakes.slots.clone(),
        translate_timeout,
        shutdown,
        slack: fakes.slack.clone(),
    }
}

async fn memory_db() -> Db {
    let db = SqlitePoolOptions::new()
        .max_connections(1)
        .connect("sqlite::memory:")
        .await
        .unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    db
}

async fn spawn() -> Harness {
    spawn_with(TRANSLATE_TIMEOUT).await
}

/// Serve the real router on an ephemeral port against an in-memory DB.
async fn spawn_with(translate_timeout: Duration) -> Harness {
    let db = memory_db().await;
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'proj', '/tmp/p1', '2026-01-01')")
        .execute(&db)
        .await
        .unwrap();
    set_setting(&db, "feature.integrations.slack", "true").await.unwrap();
    let token = super::super::load_or_create_token(&db).await.unwrap();
    // A second load returns the persisted token instead of a new one.
    assert_eq!(super::super::load_or_create_token(&db).await.unwrap(), token);
    let api = InboxApiState::default();
    api.set_token(token.clone());
    let app_data = std::env::temp_dir().join(format!(
        "puppeteer-inbox-http-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&app_data).unwrap();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let fakes = Fakes::new(&db, &app_data);
    let (shutdown, shutdown_rx) = watch::channel(false);
    let state = test_state(
        &db,
        &api,
        &fakes,
        translate_timeout,
        port,
        shutdown_rx.clone(),
    );
    let served = tokio::spawn(async move {
        axum::serve(listener, router(state))
            .with_graceful_shutdown(stopped(shutdown_rx))
            .await
            .unwrap();
    });
    Harness {
        base: format!("http://127.0.0.1:{}", port),
        port,
        token,
        api,
        app_data,
        client: reqwest::Client::new(),
        db,
        fakes,
        shutdown,
        served,
    }
}

impl Harness {
    fn translate(&self, body: serde_json::Value) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/v1/translate", self.base))
            .bearer_auth(&self.token)
            .header("Content-Type", "application/json")
            .body(body.to_string())
    }

    fn grammar(&self, body: serde_json::Value) -> reqwest::RequestBuilder {
        self.client
            .post(format!("{}/v1/grammar", self.base))
            .bearer_auth(&self.token)
            .header("Content-Type", "application/json")
            .body(body.to_string())
    }

    fn translate_sse(&self, text: &str) -> reqwest::RequestBuilder {
        self.translate(json!({ "text": text }))
            .header("Accept", "text/event-stream")
    }
}

#[tokio::test]
async fn end_to_end_contract() {
    let h = spawn().await;

    // /health needs no auth.
    let r = h.client.get(format!("{}/health", h.base)).send().await.unwrap();
    assert_eq!(r.status(), 200);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v["app"], "puppeteer");
    assert_eq!(v["api"], 1);
    assert_eq!(
        v["features"],
        json!(["translate", "grammar", "slack-thread-link"])
    );

    // Auth.
    let r = h.client.get(format!("{}/v1/projects", h.base)).send().await.unwrap();
    assert_eq!(r.status(), 401);
    let r = h
        .client
        .get(format!("{}/v1/projects", h.base))
        .bearer_auth("wrong")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let r = h
        .client
        .get(format!("{}/v1/projects", h.base))
        .bearer_auth(&h.token)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v, json!([{ "id": "p1", "name": "proj" }]));

    // Origin / Host guards.
    let r = h
        .client
        .get(format!("{}/health", h.base))
        .header("Origin", "https://evil.com")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let r = h
        .client
        .get(format!("{}/health", h.base))
        .header("Host", format!("evil.com:{}", h.port))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let r = h
        .client
        .get(format!("{}/health", h.base))
        .header("Host", format!("localhost:{}", h.port))
        .header("Origin", "chrome-extension://abc")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers().get("access-control-allow-origin").unwrap(),
        "chrome-extension://abc"
    );

    // CORS preflight.
    let r = h
        .client
        .request(Method::OPTIONS, format!("{}/v1/slack-threads", h.base))
        .header("Origin", "chrome-extension://abc")
        .header("Access-Control-Request-Method", "POST")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    let allowed = r
        .headers()
        .get("access-control-allow-headers")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    for h in [
        "Authorization",
        "Content-Type",
        "X-Puppeteer-Project-Id",
        "X-Puppeteer-Title",
    ] {
        assert!(allowed.contains(h), "{allowed}");
    }
    // An old extension's zip upload (with the legacy headers) passes CORS
    // and gets the 415 hint.
    let r = h
        .client
        .post(format!("{}/v1/slack-threads", h.base))
        .bearer_auth(&h.token)
        .header("Origin", "chrome-extension://abc")
        .header("Content-Type", "application/zip")
        .header("X-Puppeteer-Project-Id", "p1")
        .header("X-Puppeteer-Title", "Old")
        .body("zip")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 415);
    assert_eq!(
        r.headers().get("access-control-allow-origin").unwrap(),
        "chrome-extension://abc"
    );

    // Oversized body: announce Content-Length > 16 KB but send only the
    // headers over a raw socket. The server must answer 413 from the header
    // alone (before reading the body), so this is deterministic.
    {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", h.port)).await.unwrap();
        let req = format!(
            "POST /v1/slack-threads HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\
             Authorization: Bearer {}\r\nContent-Type: application/json\r\n\
             Content-Length: {}\r\n\r\n",
            h.port,
            h.token,
            MAX_SLACK_BODY_BYTES + 1
        );
        sock.write_all(req.as_bytes()).await.unwrap();
        let mut buf = vec![0u8; 1024];
        let n = sock.read(&mut buf).await.unwrap();
        let head = String::from_utf8_lossy(&buf[..n]);
        assert!(head.starts_with("HTTP/1.1 413"), "{}", head);
        assert!(head.contains("payload exceeds 16 KB"), "{}", head);
    }

    // Token regeneration takes effect immediately.
    let old = h.token.clone();
    h.api.set_token(super::super::generate_token());
    let r = h
        .client
        .get(format!("{}/v1/projects", h.base))
        .bearer_auth(&old)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    let _ = std::fs::remove_dir_all(&h.app_data);
}

async fn code_and_error(r: reqwest::RequestBuilder) -> (u16, String) {
    let r = r.send().await.unwrap();
    let code = r.status().as_u16();
    let v: serde_json::Value = r.json().await.unwrap();
    (code, v["error"].as_str().unwrap_or("").to_string())
}

/// Parse an SSE body into `(event, data)` pairs (comments skipped).
fn sse_events(body: &str) -> Vec<(String, serde_json::Value)> {
    body.split("\n\n")
        .filter_map(|block| {
            let mut event = None;
            let mut data = None;
            for line in block.lines() {
                if let Some(e) = line.strip_prefix("event:") {
                    event = Some(e.trim().to_string());
                } else if let Some(d) = line.strip_prefix("data:") {
                    data = serde_json::from_str(d.trim()).ok();
                }
            }
            Some((event?, data?))
        })
        .collect()
}

#[tokio::test]
async fn translate_validation_errors() {
    let h = spawn().await;
    // 401 before anything else.
    let r = h
        .client
        .post(format!("{}/v1/translate", h.base))
        .header("Content-Type", "application/json")
        .body(r#"{"text":"hi"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    // 415 non-JSON.
    let (code, _) = code_and_error(
        h.client
            .post(format!("{}/v1/translate", h.base))
            .bearer_auth(&h.token)
            .header("Content-Type", "text/plain")
            .body(r#"{"text":"hi"}"#),
    )
    .await;
    assert_eq!(code, 415);
    // 400 invalid JSON / empty text.
    let (code, _) = code_and_error(
        h.client
            .post(format!("{}/v1/translate", h.base))
            .bearer_auth(&h.token)
            .header("Content-Type", "application/json; charset=utf-8")
            .body("{nope"),
    )
    .await;
    assert_eq!(code, 400);
    let (code, err) = code_and_error(h.translate(json!({ "text": "  \n " }))).await;
    assert_eq!((code, err.as_str()), (400, "text is empty"));
    // 413 text too long, and body too large.
    let long = "a".repeat(MAX_INPUT_CHARS + 1);
    let (code, err) = code_and_error(h.translate(json!({ "text": long }))).await;
    assert_eq!((code, err.as_str()), (413, "text exceeds 8000 characters"));
    let huge = "a".repeat(MAX_TRANSLATE_BODY_BYTES + 1);
    let (code, _) = code_and_error(h.translate(json!({ "text": huge }))).await;
    assert_eq!(code, 413);
    // 503 submit failure, 502 engine error.
    let (code, err) = code_and_error(h.translate(json!({ "text": "fail-submit" }))).await;
    assert_eq!(
        (code, err.as_str()),
        (
            503,
            "translation engine unavailable: Failed to spawn sidecar"
        )
    );
    let (code, err) = code_and_error(h.translate(json!({ "text": "engine-error" }))).await;
    assert_eq!((code, err.as_str()), (502, "boom"));
    // Engine messages meant for the UI are mapped to English.
    let (code, err) = code_and_error(h.translate(json!({ "text": "session-ended" }))).await;
    assert_eq!(
        (code, err.as_str()),
        (502, "translation ended unexpectedly")
    );
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn translate_json_happy_path() {
    let h = spawn().await;
    let r = h
        .translate(json!({ "text": "Hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v, json!({ "text": "Xin chào", "targetLang": "vi" }));
    let r = h
        .translate(json!({ "text": "Hello", "targetLang": "ja" }))
        .send()
        .await
        .unwrap();
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v["targetLang"], "ja");
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn translate_sse_streams_chunks_then_done() {
    let h = spawn().await;
    let r = h.translate_sse("Hello").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert!(r
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .starts_with("text/event-stream"));
    let events = sse_events(&r.text().await.unwrap());
    assert_eq!(
        events,
        vec![
            ("chunk".to_string(), json!({ "delta": "Xin " })),
            ("chunk".to_string(), json!({ "delta": "chào" })),
            (
                "done".to_string(),
                json!({ "text": "Xin chào", "targetLang": "vi" })
            ),
        ]
    );
    // Engine error → terminal `error` event (status already 200).
    let r = h.translate_sse("engine-error").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        sse_events(&r.text().await.unwrap()),
        vec![("error".to_string(), json!({ "error": "boom" }))]
    );
    // Errors before streaming starts stay plain JSON responses.
    let (code, _) = code_and_error(h.translate_sse("fail-submit")).await;
    assert_eq!(code, 503);
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn translate_limits_in_flight_requests() {
    let h = spawn().await;
    let mut open = Vec::new();
    for _ in 0..MAX_TRANSLATE_IN_FLIGHT {
        let r = h.translate_sse("hang").send().await.unwrap();
        assert_eq!(r.status(), 200);
        open.push(r);
    }
    let (code, _) = code_and_error(h.translate(json!({ "text": "Hello" }))).await;
    assert_eq!(code, 429);
    // Finishing one stream frees its slot.
    let tx = h.fakes.held.lock().unwrap().remove(0);
    tx.send(TurnEvent::Done("ok".into())).unwrap();
    let first = open.remove(0);
    assert_eq!(sse_events(&first.text().await.unwrap())[0].0, "done");
    let r = h
        .translate(json!({ "text": "Hello" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn grammar_endpoint() {
    let h = spawn_with(Duration::from_millis(200)).await;
    let r = h
        .client
        .post(format!("{}/v1/grammar", h.base))
        .header("Content-Type", "application/json")
        .body(r#"{"text":"hi"}"#)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);

    // Happy path: fenced JSON answer is parsed; explainLang echoes back.
    let r = h
        .grammar(json!({ "text": "He go", "explainLang": "en" }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(
        v,
        json!({
            "corrected": "He goes",
            "issues": [{ "original": "go", "suggestion": "goes", "explanation": "ngôi thứ ba số ít" }],
            "explainLang": "en"
        })
    );
    let v: serde_json::Value = h
        .grammar(json!({ "text": "He go" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(v["explainLang"], "vi");

    // Errors.
    let (code, err) = code_and_error(h.grammar(json!({ "text": " " }))).await;
    assert_eq!((code, err.as_str()), (400, "text is empty"));
    let long = "a".repeat(MAX_INPUT_CHARS + 1);
    let (code, _) = code_and_error(h.grammar(json!({ "text": long }))).await;
    assert_eq!(code, 413);
    let (code, err) = code_and_error(h.grammar(json!({ "text": "bad-json" }))).await;
    assert_eq!((code, err.as_str()), (502, "invalid grammar result"));
    let (code, err) = code_and_error(h.grammar(json!({ "text": "engine-error" }))).await;
    assert_eq!((code, err.as_str()), (502, "boom"));
    let (code, err) = code_and_error(h.grammar(json!({ "text": "fail-submit" }))).await;
    assert_eq!(
        (code, err.as_str()),
        (503, "grammar engine unavailable: Failed to spawn sidecar")
    );
    let (code, err) = code_and_error(h.grammar(json!({ "text": "hang" }))).await;
    assert_eq!((code, err.as_str()), (504, "timeout"));
    assert_eq!(h.fakes.abandoned().len(), 1);

    // Shares the in-flight slots with /v1/translate.
    let mut open = Vec::new();
    for _ in 0..MAX_TRANSLATE_IN_FLIGHT {
        open.push(h.translate_sse("hang").send().await.unwrap());
    }
    let (code, err) = code_and_error(h.grammar(json!({ "text": "He go" }))).await;
    assert_eq!((code, err.as_str()), (429, "too many requests in flight"));
    drop(open);
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn translate_timeouts() {
    let h = spawn_with(Duration::from_millis(200)).await;
    let (code, err) = code_and_error(h.translate(json!({ "text": "hang" }))).await;
    assert_eq!((code, err.as_str()), (504, "timeout"));
    let r = h.translate_sse("hang").send().await.unwrap();
    assert_eq!(
        sse_events(&r.text().await.unwrap()),
        vec![("error".to_string(), json!({ "error": "timeout" }))]
    );
    // Both timed-out turns were handed back so they can't block the queue.
    assert_eq!(h.fakes.abandoned(), vec![1, 2]);
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn shutdown_ends_open_streams_and_frees_the_port() {
    let h = spawn().await;
    let r = h.translate_sse("hang").send().await.unwrap();
    assert_eq!(r.status(), 200);
    h.shutdown.send(true).unwrap();
    assert_eq!(
        sse_events(&r.text().await.unwrap()),
        vec![("error".to_string(), json!({ "error": "server stopping" }))]
    );
    tokio::time::timeout(Duration::from_secs(2), h.served)
        .await
        .expect("graceful shutdown finished")
        .unwrap();
    assert!(tokio::net::TcpListener::bind(("127.0.0.1", h.port))
        .await
        .is_ok());
    let _ = std::fs::remove_dir_all(&h.app_data);
}

/// Poll until all translate permits are free again (or fail after 5 s).
async fn wait_all_permits(slots: &Semaphore) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while slots.available_permits() < MAX_TRANSLATE_IN_FLIGHT {
        assert!(
            tokio::time::Instant::now() < deadline,
            "permit not released: {} free",
            slots.available_permits()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn client_disconnect_releases_the_translate_permit() {
    let h = spawn().await;
    // SSE: dropping the open stream frees its slot.
    let r = h.translate_sse("hang").send().await.unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        h.fakes.slots.available_permits(),
        MAX_TRANSLATE_IN_FLIGHT - 1
    );
    drop(r);
    wait_all_permits(&h.fakes.slots).await;
    // JSON: the client gives up while the server is still waiting.
    let r = h
        .translate(json!({ "text": "hang" }))
        .timeout(Duration::from_millis(300))
        .send()
        .await;
    assert!(r.unwrap_err().is_timeout());
    wait_all_permits(&h.fakes.slots).await;
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn translate_cors_preflight_from_extension() {
    let h = spawn().await;
    let r = h
        .client
        .request(Method::OPTIONS, format!("{}/v1/translate", h.base))
        .header("Origin", "chrome-extension://abc")
        .header("Access-Control-Request-Method", "POST")
        .header(
            "Access-Control-Request-Headers",
            "authorization,content-type",
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    assert_eq!(
        r.headers().get("access-control-allow-origin").unwrap(),
        "chrome-extension://abc"
    );
    let allowed = r
        .headers()
        .get("access-control-allow-headers")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert!(allowed.contains("Authorization") && allowed.contains("Content-Type"));
    // The actual request carries ACAO too.
    let r = h
        .translate(json!({ "text": "Hello" }))
        .header("Origin", "chrome-extension://abc")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        r.headers().get("access-control-allow-origin").unwrap(),
        "chrome-extension://abc"
    );
    let _ = std::fs::remove_dir_all(&h.app_data);
}

#[tokio::test]
async fn slack_post_in_flight_during_shutdown_is_rejected() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = spawn().await;
    let body = json!({ "url": LINK }).to_string();
    let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", h.port))
        .await
        .unwrap();
    let head = format!(
        "POST /v1/slack-threads HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\
         Authorization: Bearer {}\r\nContent-Type: application/json\r\n\
         Content-Length: {}\r\n\r\n",
        h.port,
        h.token,
        body.len()
    );
    // Headers now, body only after the server has started stopping.
    sock.write_all(head.as_bytes()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    h.shutdown.send(true).unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    sock.write_all(body.as_bytes()).await.unwrap();
    let mut resp = String::new();
    sock.read_to_string(&mut resp).await.unwrap();
    assert!(resp.starts_with("HTTP/1.1 503"), "{}", resp);
    assert!(resp.contains("server stopping"), "{}", resp);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slack_threads")
        .fetch_one(&h.db)
        .await
        .unwrap();
    assert_eq!(n, 0);
    let _ = std::fs::remove_dir_all(&h.app_data);
}

fn slack(h: &Harness, body: &str) -> reqwest::RequestBuilder {
    h.client
        .post(format!("{}/v1/slack-threads", h.base))
        .bearer_auth(&h.token)
        .header("Content-Type", "application/json; charset=utf-8")
        .body(body.to_string())
}

async fn slack_json(r: reqwest::RequestBuilder) -> (u16, serde_json::Value) {
    let r = r.send().await.unwrap();
    (r.status().as_u16(), r.json().await.unwrap())
}

const LINK: &str = "https://malme.slack.com/archives/C0B83GHDTFG/p1789877283026359";

#[tokio::test]
async fn slack_threads_endpoint_is_404_while_slack_is_off() {
    let h = spawn().await;
    set_setting(&h.db, "feature.integrations.slack", "false").await.unwrap();
    let health = |h: &Harness| h.client.get(format!("{}/health", h.base)).send();
    let v: serde_json::Value = health(&h).await.unwrap().json().await.unwrap();
    assert_eq!(v["features"], json!(["translate", "grammar"]), "not advertised while off");
    let (code, v) = slack_json(slack(&h, &json!({ "url": LINK }).to_string())).await;
    assert_eq!(code, 404);
    assert_eq!(v["error"], "not found");
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slack_threads")
        .fetch_one(&h.db)
        .await
        .unwrap();
    assert_eq!(n, 0, "no thread is received");

    set_setting(&h.db, "feature.integrations.slack", "true").await.unwrap();
    let v: serde_json::Value = health(&h).await.unwrap().json().await.unwrap();
    assert_eq!(v["features"], json!(["translate", "grammar", "slack-thread-link"]));
    let (code, _) = slack_json(slack(&h, &json!({ "url": LINK }).to_string())).await;
    assert_eq!(code, 202);
}

#[tokio::test]
async fn slack_threads_endpoint_status_codes() {
    let h = spawn().await;
    // No token → created straight into error/no_token (still 202).
    let (code, v) = slack_json(slack(&h, &json!({ "url": LINK }).to_string())).await;
    assert_eq!(code, 202);
    assert_eq!(v["status"], "created");
    assert_eq!(v["fetchStatus"], "error");
    assert_eq!(v["errorCode"], "no_token");
    let first = v["id"].as_str().unwrap().to_string();

    // With a token → pending; re-sending the same thread → existing, same id.
    h.fakes.slack_tokens.set(&h.db, "s1", "xoxp-test").await;
    let reply = format!(
        "{}?thread_ts=1789877283.026359&cid=C0B83GHDTFG",
        LINK.replace("p1789877283026359", "p1789877300000100")
    );
    let (code, v) = slack_json(slack(
        &h,
        &json!({ "url": reply, "projectId": "p1" }).to_string(),
    ))
    .await;
    assert_eq!(code, 202);
    assert_eq!(
        v,
        json!({ "id": first, "status": "existing", "fetchStatus": "pending" })
    );
    let (code, v) = slack_json(slack(&h, &json!({ "url": "https://acme.slack.com/archives/C0000000001/p1789877283026359", "title": "Mine" }).to_string())).await;
    assert_eq!(code, 202);
    assert_eq!(v["status"], "created");
    assert_eq!(v["fetchStatus"], "pending");
    assert!(v.get("errorCode").is_none());
    // Project only assigned while the thread had none; title kept custom.
    let (pid, title, custom): (Option<String>, String, i64) = sqlx::query_as(
        "SELECT project_id, title, title_custom FROM slack_threads WHERE id = ?",
    )
    .bind(&first)
    .fetch_one(&h.db)
    .await
    .unwrap();
    assert_eq!(
        (pid.as_deref(), title.as_str(), custom),
        (Some("p1"), "Slack thread", 0)
    );
    let id2 = v["id"].as_str().unwrap();
    let t: (String, i64) =
        sqlx::query_as("SELECT title, title_custom FROM slack_threads WHERE id = ?")
            .bind(id2)
            .fetch_one(&h.db)
            .await
            .unwrap();
    assert_eq!(t, ("Mine".to_string(), 1));

    // 400s with codes.
    for (body, code) in [
        (r#"{"url":"abc"}"#.to_string(), "invalid_link"),
        (r#"{}"#.to_string(), "invalid_link"),
        (
            json!({ "url": LINK.replace("C0B83GHDTFG", "D0B83GHDTFG") }).to_string(),
            "dm_unsupported",
        ),
        (
            json!({ "url": LINK, "projectId": "nope" }).to_string(),
            "invalid_project",
        ),
        (
            json!({ "url": LINK, "title": "  " }).to_string(),
            "invalid_title",
        ),
        (
            json!({ "url": LINK, "title": "x".repeat(201) }).to_string(),
            "invalid_title",
        ),
        ("{nope".to_string(), "invalid_json"),
        ("[1]".to_string(), "invalid_json"),
    ] {
        let (status, v) = slack_json(slack(&h, &body)).await;
        assert_eq!((status, v["code"].as_str()), (400, Some(code)), "{}", body);
        assert!(v["error"].is_string());
    }
    // Zip / markdown → 415 with the migration hint.
    for ct in ["application/zip", "text/markdown", "text/plain"] {
        let r = h
            .client
            .post(format!("{}/v1/slack-threads", h.base))
            .bearer_auth(&h.token)
            .header("Content-Type", ct)
            .body("x")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 415);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["error"], SLACK_JSON_ONLY);
    }
    // > 16 KB → 413; no auth → 401.
    let big = json!({ "url": LINK, "title": "x".repeat(MAX_SLACK_BODY_BYTES) }).to_string();
    let (code, _) = slack_json(slack(&h, &big)).await;
    assert_eq!(code, 413);
    let r = h
        .client
        .post(format!("{}/v1/slack-threads", h.base))
        .header("Content-Type", "application/json")
        .body(json!({ "url": LINK }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
    let n: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM slack_threads")
        .fetch_one(&h.db)
        .await
        .unwrap();
    assert_eq!(n, 2);
    let _ = std::fs::remove_dir_all(&h.app_data);
}

/// Everything `toggle` / `start_locked` need, minus the HTTP harness.
struct Lifecycle {
    db: Db,
    api: InboxApiState,
    fakes: Fakes,
}

impl Lifecycle {
    async fn new() -> Self {
        let api = InboxApiState::default();
        api.set_token("t".into());
        let db = memory_db().await;
        let app_data = std::env::temp_dir();
        Lifecycle {
            fakes: Fakes::new(&db, &app_data),
            db,
            api,
        }
    }

    fn make(&self) -> impl FnOnce(u16, watch::Receiver<bool>) -> HttpState + '_ {
        move |port, shutdown| {
            test_state(
                &self.db,
                &self.api,
                &self.fakes,
                TRANSLATE_TIMEOUT,
                port,
                shutdown,
            )
        }
    }

    /// `set_enabled` without an `AppHandle`, on an ephemeral port.
    async fn try_set(&self, enabled: bool) -> Result<(), String> {
        toggle(&self.api, &self.db, enabled, 0..=0, self.make()).await
    }

    async fn set(&self, enabled: bool) {
        self.try_set(enabled).await.unwrap();
    }

    /// What the `features::apply` hook runs.
    async fn follow(&self) {
        follow(&self.api, &self.db, 0..=0, self.make()).await;
    }

    async fn feature_on(&self) -> bool {
        features::is_on(&self.db, FEATURE).await
    }

    async fn health(&self) -> bool {
        let Some(port) = self.api.port() else {
            return false;
        };
        reqwest::get(format!("http://127.0.0.1:{}/health", port))
            .await
            .is_ok_and(|r| r.status() == 200)
    }
}

#[tokio::test]
async fn toggle_starts_and_stops_the_listener() {
    let l = Lifecycle::new().await;
    l.set(true).await;
    let port = l.api.port().expect("listening");
    assert!(l.health().await);
    assert!(l.api.info().enabled && l.api.info().running);
    l.set(true).await; // already running → same server
    assert_eq!(l.api.port(), Some(port));

    l.set(false).await;
    assert!(!l.api.info().running && !l.api.info().enabled);
    assert!(!l.feature_on().await);
    // Port released: the task is gone and the port can be bound again.
    // Not probed with `connect`: on macOS under load a refused loopback
    // connect can come back `Ok` with a dead socket.
    assert!(l.api.server.lock().await.is_none());
    assert!(tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .is_ok());

    l.set(true).await;
    assert!(l.health().await);
    l.set(false).await;
}

#[tokio::test]
async fn start_is_a_noop_when_disabled() {
    // Startup spawn racing with an early "off": the re-check under the
    // lock keeps the server down.
    let l = Lifecycle::new().await;
    l.api.set_enabled(false);
    let mut slot = l.api.server.lock().await;
    start_locked(&mut slot, &l.api, 0..=0, l.make()).await;
    assert!(slot.is_none());
    assert!(l.api.port().is_none());
}

#[tokio::test]
async fn start_replaces_a_handle_whose_task_already_exited() {
    // e.g. `axum::serve` failed: the stale handle must not block a restart.
    let l = Lifecycle::new().await;
    l.api.set_enabled(true);
    {
        let (shutdown, _) = watch::channel(false);
        let task = tokio::spawn(async {});
        while !task.is_finished() {
            tokio::task::yield_now().await;
        }
        *l.api.server.lock().await = Some(ServerHandle { shutdown, task });
    }
    let mut slot = l.api.server.lock().await;
    start_locked(&mut slot, &l.api, 0..=0, l.make()).await;
    assert!(slot.as_ref().is_some_and(|h| !h.task.is_finished()));
    drop(slot);
    assert!(l.health().await);
    l.set(false).await;
}

#[tokio::test]
async fn concurrent_toggles_leave_db_and_server_consistent() {
    let l = Arc::new(Lifecycle::new().await);
    let mut tasks = Vec::new();
    for i in 0..12 {
        let l = l.clone();
        tasks.push(tokio::spawn(async move { l.set(i % 2 == 0).await }));
    }
    for t in tasks {
        t.await.unwrap();
    }
    let stored = l.feature_on().await;
    assert_eq!(stored, l.api.enabled());
    assert_eq!(stored, l.api.info().running);
    assert_eq!(stored, l.health().await);
    l.set(false).await;
}

async fn stored_switch(db: &Db) -> Option<String> {
    sqlx::query_scalar("SELECT value FROM settings WHERE key = ?")
        .bind(super::super::ENABLED_SETTING_KEY)
        .fetch_optional(db)
        .await
        .unwrap()
}

#[tokio::test]
async fn fresh_install_binds_no_port() {
    let l = Lifecycle::new().await;
    crate::features::seed::seed(&l.db).await.unwrap();
    // Startup (lib.rs): the feature decides, then the spawn re-checks.
    l.api.set_enabled(l.feature_on().await);
    let mut slot = l.api.server.lock().await;
    start_locked(&mut slot, &l.api, 0..=0, l.make()).await;
    assert!(slot.is_none());
    drop(slot);
    // The hook path stays closed too.
    l.follow().await;
    assert!(l.api.server.lock().await.is_none());
    assert!(!l.api.info().enabled && !l.api.info().running);
}

#[tokio::test]
async fn turning_the_module_off_stops_the_server_and_keeps_the_prop() {
    let l = Lifecycle::new().await;
    l.set(true).await;
    let port = l.api.port().expect("listening");

    set_setting(&l.db, "feature.integrations", "false").await.unwrap();
    l.follow().await;
    assert!(!l.api.info().enabled && !l.api.info().running);
    // See `toggle_starts_and_stops_the_listener` for why not `connect`.
    assert!(l.api.server.lock().await.is_none());
    assert!(tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .is_ok());
    assert_eq!(stored_switch(&l.db).await.as_deref(), Some("true"), "prop choice kept");

    set_setting(&l.db, "feature.integrations", "true").await.unwrap();
    l.follow().await;
    assert!(l.health().await, "module back on: the prop is on again");

    // Turning the prop off goes through the same hook.
    set_setting(&l.db, super::super::ENABLED_SETTING_KEY, "false").await.unwrap();
    l.follow().await;
    assert!(!l.api.info().running);
}

#[tokio::test]
async fn turning_on_is_refused_while_the_module_is_off() {
    let l = Lifecycle::new().await;
    set_setting(&l.db, "feature.integrations", "false").await.unwrap();
    assert_eq!(
        l.try_set(true).await.unwrap_err(),
        "feature_disabled: integrations"
    );
    assert_eq!(stored_switch(&l.db).await, None, "nothing written");
    assert!(l.api.server.lock().await.is_none());
    // Turning off is always allowed.
    l.set(false).await;
    assert_eq!(stored_switch(&l.db).await.as_deref(), Some("false"));
}

#[tokio::test]
async fn turning_on_while_the_switch_cannot_be_read_says_busy_not_off() {
    let l = Lifecycle::new().await;
    // A pool without the settings table: every switch read fails, as a
    // timed-out pool does.
    let broken = sqlx::sqlite::SqlitePoolOptions::new()
        .connect("sqlite::memory:")
        .await
        .unwrap();
    let err = toggle(&l.api, &broken, true, 0..=0, l.make())
        .await
        .unwrap_err();
    assert!(err.starts_with("database_busy: "), "{err}");
    assert!(l.api.server.lock().await.is_none(), "nothing started");
}
