use super::*;

/// A 1×1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, 0x49, 0x48, 0x44, 0x52, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0,
    0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 0x05, 0,
    0x01, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0, 0, 0, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

struct Dir(PathBuf);

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn temp() -> Dir {
    let dir = std::env::temp_dir().join(format!("puppeteer-image-assets-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(dir.join("runs")).unwrap();
    Dir(dir)
}

fn b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

fn hash_name(bytes: &[u8], ext: &str) -> String {
    format!("{}.{ext}", hex::encode(&Sha256::digest(bytes)[..8]))
}

fn image(data: &str, media: &str) -> Value {
    json!({ "type": "image", "source": { "type": "base64", "data": data, "media_type": media } })
}

fn tool_result(content: Value) -> Value {
    json!({ "type": "user", "message": { "role": "user", "content": [
        { "type": "tool_result", "tool_use_id": "toolu_1", "content": content }
    ] } })
}

/// Shaped like a real live line: both copies, plus the keys around them.
fn live_line(data: &str) -> Value {
    json!({
        "type": "user",
        "message": { "role": "user", "content": [
            { "tool_use_id": "toolu_1", "type": "tool_result", "content": [image(data, "image/png")] }
        ] },
        "parent_tool_use_id": null,
        "session_id": "s1",
        "uuid": "u1",
        "timestamp": "2026-11-15T17:12:08.927Z",
        "tool_use_result": { "type": "image", "status": "ok", "file": {
            "base64": data, "type": "image/png", "originalSize": 415090,
            "dimensions": { "originalWidth": 1, "originalHeight": 1 }
        } },
        "tool_result_meta": [{ "id": "toolu_1", "permission_decision": { "decision": "accept" } }]
    })
}

fn files(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    names.sort();
    names
}

#[test]
fn a_tool_result_png_becomes_a_file_and_a_ref() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let mut v = tool_result(json!([image(&b64(PNG), "image/png")]));
    assert!(extract_tool_result_images(&mut v, &dir));
    let name = hash_name(PNG, "png");
    assert_eq!(name.len(), 16 + 4);
    assert_eq!(std::fs::read(dir.join(&name)).unwrap(), PNG);
    assert_eq!(
        v.pointer("/message/content/0/content/0/source").unwrap(),
        &json!({ "type": FILE_SOURCE, "path": format!("images/{name}"), "media_type": "image/png" })
    );
}

#[test]
fn both_copies_of_a_live_line_become_one_file() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let mut v = live_line(&b64(PNG));
    let before = v.clone();
    assert!(extract_tool_result_images(&mut v, &dir));
    let name = hash_name(PNG, "png");
    assert_eq!(files(&dir), vec![name.clone()]);
    let file = v.pointer("/tool_use_result/file").unwrap();
    assert!(file.get("base64").is_none());
    assert_eq!(file["path"], json!(format!("images/{name}")));
    assert_eq!(file["originalSize"], json!(415090));
    assert_eq!(file["dimensions"], before["tool_use_result"]["file"]["dimensions"]);
    assert_eq!(v["tool_use_result"]["status"], json!("ok"), "the routing recorder reads it");
    for key in ["session_id", "uuid", "timestamp", "tool_result_meta", "parent_tool_use_id"] {
        assert_eq!(v[key], before[key], "{key}");
    }
    assert!(!v.to_string().contains("base64\""), "no base64 left: {v}");
}

#[test]
fn the_same_image_in_two_lines_is_written_once() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let mut a = tool_result(json!([image(&b64(PNG), "image/png")]));
    assert!(extract_tool_result_images(&mut a, &dir));
    let file = dir.join(hash_name(PNG, "png"));
    let first = std::fs::metadata(&file).unwrap().modified().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut b = tool_result(json!([image(&b64(PNG), "image/png")]));
    assert!(extract_tool_result_images(&mut b, &dir));
    assert_eq!(std::fs::metadata(&file).unwrap().modified().unwrap(), first, "not rewritten");
    assert_eq!(files(&dir).len(), 1);
    assert_eq!(a, b);
}

#[test]
fn lines_without_a_tool_result_image_are_unchanged() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    for v in [
        json!({ "type": "user", "message": { "content": "hello" } }),
        tool_result(json!("plain text")),
        tool_result(json!([{ "type": "text", "text": "ok" }])),
        json!({ "type": "assistant", "message": { "content": [{ "type": "tool_result", "content": [image(&b64(PNG), "image/png")] }] } }),
    ] {
        let mut m = v.clone();
        assert!(!extract_tool_result_images(&mut m, &dir));
        assert_eq!(m, v);
    }
    assert!(!dir.exists());
}

#[test]
fn an_unknown_type_or_bad_base64_stays_inline() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    for v in [
        tool_result(json!([image(&b64(b"<svg/>"), "image/svg+xml")])),
        tool_result(json!([image("not base64 !!", "image/png")])),
    ] {
        let mut m = v.clone();
        assert!(!extract_tool_result_images(&mut m, &dir));
        assert_eq!(m, v);
    }
}

#[test]
fn a_failed_write_keeps_the_base64() {
    let t = temp();
    // A file where the images folder should be: it cannot be created.
    let run = t.0.join("runs/r1");
    std::fs::write(&run, b"x").unwrap();
    let mut v = live_line(&b64(PNG));
    let before = v.clone();
    assert!(!extract_tool_result_images(&mut v, &run.join("images")));
    assert_eq!(v, before);
}

#[test]
fn a_prompt_image_is_left_alone() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let v = json!({ "type": "user", "message": { "content": [{ "type": "text", "text": "see" }, image(&b64(PNG), "image/png")] } });
    let mut m = v.clone();
    assert!(!extract_tool_result_images(&mut m, &dir));
    assert_eq!(m, v);
}

#[test]
fn refs_and_api_file_sources_are_left_alone() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let mut once = live_line(&b64(PNG));
    assert!(extract_tool_result_images(&mut once, &dir));
    let mut again = once.clone();
    assert!(!extract_tool_result_images(&mut again, &dir), "idempotent");
    assert_eq!(again, once);
    let api = tool_result(json!([{ "type": "image", "source": { "type": "file", "file_id": "file_01" } }]));
    let mut m = api.clone();
    assert!(!extract_tool_result_images(&mut m, &dir));
    assert_eq!(m, api);
}

#[test]
fn rewrite_line_touches_only_claude_lines_with_images() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let line = live_line(&b64(PNG)).to_string();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    let (same, kept) = rewrite_line("codex", line.clone(), Some(parsed.clone()), &dir);
    assert_eq!((same, kept), (line.clone(), Some(parsed.clone())));
    assert!(!dir.exists());
    let (out, value) = rewrite_line("claude", line.clone(), Some(parsed), &dir);
    assert_eq!(serde_json::from_str::<Value>(&out).unwrap(), value.unwrap(), "the emitted value is the logged one");
    assert!(!out.contains("\"base64\""));
    // R5: the payload loses the picture (a real one is 300-600 KB; this 1x1 PNG still shrinks).
    assert!(out.len() < line.len());
    assert_eq!(rewrite_line("claude", "not json \"base64\"".into(), None, &dir).0, "not json \"base64\"");
    let plain = r#"{"type":"assistant"}"#.to_string();
    assert_eq!(rewrite_line("claude", plain.clone(), Some(json!({ "type": "assistant" })), &dir).0, plain);
}

#[test]
fn a_real_sized_line_shrinks_by_more_than_ninety_percent() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    // ~300 KB of image bytes, the p50 of the measured logs.
    let mut bytes = PNG.to_vec();
    bytes.extend((0..300_000u32).map(|i| (i % 251) as u8));
    let line = live_line(&b64(&bytes)).to_string();
    let parsed: Value = serde_json::from_str(&line).unwrap();
    let (out, _) = rewrite_line("claude", line.clone(), Some(parsed), &dir);
    assert!(out.len() * 10 < line.len(), "{} -> {}", line.len(), out.len());
}

#[test]
fn a_crash_after_the_image_write_leaves_only_an_unreferenced_file() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    // A torn temp file from an earlier crash mid-write.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".dead.tmp"), b"partial").unwrap();
    // The image is in place before the line naming it exists; the line is then lost.
    let mut lost = live_line(&b64(PNG));
    assert!(extract_tool_result_images(&mut lost, &dir));
    let name = hash_name(PNG, "png");
    assert_eq!(std::fs::read(dir.join(&name)).unwrap(), PNG);
    // A later rebuild of the same line reuses the file; no second copy, no new temp.
    let mut again = live_line(&b64(PNG));
    assert!(extract_tool_result_images(&mut again, &dir));
    assert_eq!(files(&dir), vec![".dead.tmp".to_string(), name]);
}

#[test]
fn a_rebuilt_log_moves_only_image_lines() {
    let t = temp();
    let dir = t.0.join("runs/r1/images");
    let img = tool_result(json!([image(&b64(PNG), "image/png")])).to_string();
    let text = r#"{"type":"user","message":{"content":"mentions \"base64\" in text"}}"#;
    let other = r#"{"z":1,"a":{"y":2,"b":3},"type":"assistant"}"#;
    let log = format!("{other}\n{img}\r\n{text}\nnot json \"base64\"\n{other}\n");
    let out = extract_log_text(&log, &dir).unwrap();
    let lines: Vec<&str> = out.split_inclusive('\n').collect();
    let orig: Vec<&str> = log.split_inclusive('\n').collect();
    assert_eq!(lines.len(), orig.len());
    for i in [0, 2, 3, 4] {
        assert_eq!(lines[i], orig[i], "line {i} byte-identical");
    }
    assert!(lines[1].ends_with("\r\n"));
    assert!(!lines[1].contains("\"base64\""));
    assert!(out.ends_with('\n'));
    assert!(dir.join(hash_name(PNG, "png")).is_file());
    assert_eq!(extract_log_text(&format!("{other}\n{text}\n"), &dir), None);
}

#[tokio::test]
async fn split_rebuilt_log_is_claude_only_and_uses_the_logs_run_folder() {
    let t = temp();
    let log_path = t.0.join("runs/r7.log");
    let log = format!("{}\n", tool_result(json!([image(&b64(PNG), "image/png")])));
    assert_eq!(split_rebuilt_log("codex", &log_path, &log).await, None);
    let out = split_rebuilt_log("claude", &log_path, &log).await.unwrap();
    assert!(!out.contains("\"base64\""));
    assert!(t.0.join("runs/r7/images").join(hash_name(PNG, "png")).is_file());
    assert_eq!(split_rebuilt_log("claude", &log_path, "{\"type\":\"user\"}\n").await, None);
}

#[test]
fn a_fork_gets_its_own_links_to_the_images() {
    let t = temp();
    let src_log = t.0.join("runs/src.log");
    let new_log = t.0.join("runs/fork.log");
    let mut v = live_line(&b64(PNG));
    assert!(extract_tool_result_images(&mut v, &images_dir(&src_log, "src")));
    std::fs::write(images_dir(&src_log, "src").join(".x.tmp"), b"t").unwrap();
    share_with_fork(&src_log, &new_log);
    let name = hash_name(PNG, "png");
    assert_eq!(files(&images_dir(&new_log, "fork")), vec![name.clone()], "temp files are not shared");
    // The source going away leaves the fork's picture.
    std::fs::remove_dir_all(t.0.join("runs/src")).unwrap();
    assert_eq!(std::fs::read(images_dir(&new_log, "fork").join(name)).unwrap(), PNG);
}

#[test]
fn a_fork_of_a_run_without_images_creates_nothing() {
    let t = temp();
    share_with_fork(&t.0.join("runs/src.log"), &t.0.join("runs/fork.log"));
    assert!(!t.0.join("runs/fork").exists());
}

#[test]
fn images_dir_sits_in_the_run_folder() {
    assert_eq!(images_dir(Path::new("/p/.puppeteer/runs/r1.log"), "r1"), PathBuf::from("/p/.puppeteer/runs/r1/images"));
}

#[test]
fn run_images_are_recognized_by_name_and_folder() {
    assert!(is_run_image(Path::new("/p/runs/r1/images/0123456789abcdef.png")));
    assert!(is_run_image(Path::new("/p/runs/r1/images/0123456789abcdef.webp")));
    for p in [
        "/p/runs/r1/images/.0123456789abcdef.png.x.tmp",
        "/p/runs/r1/images/0123456789ABCDEF.png",
        "/p/runs/r1/images/0123456789abcdef.svg",
        "/p/runs/r1/mcp-results/0123456789abcdef.png",
        "/p/runs/r1.log",
    ] {
        assert!(!is_run_image(Path::new(p)), "{p}");
    }
}

/// The drain needs an AppHandle and a sidecar, so its wiring is checked in the
/// source; the mirror writer and the fork are run below.
#[test]
fn the_writers_call_the_helpers() {
    let sidecar = concat!(include_str!("sidecar.rs"), include_str!("sidecar/drain_tick.rs"), include_str!("sidecar/drain_line.rs"), include_str!("sidecar/drain_result.rs"), include_str!("sidecar/drain_tail.rs")).replace("\r\n", "\n");
    let rewrite = sidecar.find("let (l, parsed) = super::image_assets::rewrite_line(&engine, l, parsed, &images_dir);").expect("drain rewrites");
    let parse = sidecar.find("let parsed = serde_json::from_str::<Value>(&l).ok();").expect("parse");
    let append = sidecar.find("append_log(&log_buf, &format!(\"{}\\n\", l)).await;").expect("append");
    assert!(parse < rewrite && rewrite < append, "rewritten after the parse, before it is logged");
    assert!(sidecar.contains("image_assets::images_dir(&log_path, &run_id)"));

    let fork = include_str!("fork_core.rs");
    assert!(fork.contains("image_assets::share_with_fork(&log_path(&src.project_path, run_id), &new_log)"));

    let lib = include_str!("../lib.rs");
    assert!(lib.contains("runs::image_assets::serve_new_folders(app.handle());"), "the hook is set at startup");
}

/// Folders handed to the serve hook in this test process, by any test.
static SERVED: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// Record what the writers would serve (the app sets `allow_run_images` here).
fn record_served() {
    SERVE_FOLDER.get_or_init(|| Box::new(|dir| SERVED.lock().unwrap().push(dir.to_path_buf())));
}

/// The folders served under `root`, each once, as the asset scope would take them.
fn served_under(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = SERVED.lock().unwrap().iter().filter(|d| d.starts_with(root)).cloned().collect();
    dirs.sort();
    dirs.dedup();
    for dir in &dirs {
        assert_eq!(crate::asset_scope::run_images_dir(dir).as_ref(), Some(dir), "the scope accepts {}", dir.display());
    }
    dirs
}

/// `<tmp>/proj` (canonical, as the scope matches) with an empty runs folder.
fn project() -> (Dir, PathBuf) {
    let t = temp();
    let root = t.0.join("proj");
    std::fs::create_dir_all(root.join(".puppeteer/runs")).unwrap();
    let root = root.canonicalize().unwrap();
    (t, root)
}

const RUN_A: &str = "0b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";
const RUN_B: &str = "1b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";
const RUN_C: &str = "2b7c1d2e-3f40-4a5b-8c6d-7e8f90a1b2c3";

#[tokio::test]
async fn each_writer_makes_the_folder_it_creates_servable() {
    record_served();
    let (_t, root) = project();
    let runs = root.join(".puppeteer/runs");
    let log = |id: &str| runs.join(format!("{id}.log"));
    let dir = |id: &str| runs.join(id).join("images");

    // Live stream.
    let line = live_line(&b64(PNG));
    rewrite_line("claude", line.to_string(), Some(line), &images_dir(&log(RUN_A), RUN_A));
    // Rebuilt log.
    let rebuilt = format!("{}\n", tool_result(json!([image(&b64(PNG), "image/png")])));
    assert!(split_rebuilt_log("claude", &log(RUN_B), &rebuilt).await.is_some());
    // Fork of the live run.
    share_with_fork(&log(RUN_A), &log(RUN_C));

    assert_eq!(served_under(&root), [dir(RUN_A), dir(RUN_B), dir(RUN_C)]);
    // Nothing written, nothing served.
    share_with_fork(&log("9b7c1d2e-0000-4000-8000-000000000000"), &log("9c7c1d2e-0000-4000-8000-000000000000"));
    assert_eq!(served_under(&root).len(), 3);
}

/// A Claude transcript turn with a tool-result picture, as `~/.claude` stores it.
fn transcript_image_turn(cwd: &str, bytes: &[u8], n: u32) -> String {
    let use_line = json!({ "type": "assistant", "cwd": cwd, "message": { "role": "assistant", "content": [
        { "type": "tool_use", "id": format!("toolu_{n}"), "name": "Read", "input": { "file_path": "shot.png" } }
    ] } });
    let mut result = tool_result(json!([image(&b64(bytes), "image/png")]));
    result["cwd"] = json!(cwd);
    result["toolUseResult"] = json!({ "type": "image", "file": { "base64": b64(bytes), "type": "image/png" } });
    let reply = json!({ "type": "assistant", "cwd": cwd, "message": { "role": "assistant", "content": [
        { "type": "text", "text": format!("seen {n}") }
    ] } });
    format!("{use_line}\n{result}\n{reply}\n")
}

#[tokio::test]
async fn an_imported_or_refreshed_session_log_keeps_refs_not_base64() {
    use crate::commands::sessions::{parse_transcript, upsert_session_run_core, SyncOutcome};
    record_served();
    let (t, root) = project();
    let cwd = root.to_string_lossy().into_owned();
    let file = t.0.join("s1.jsonl");
    let prompt = json!({ "type": "user", "cwd": cwd, "message": { "role": "user", "content": "look at it" } });
    std::fs::write(&file, format!("{prompt}\n{}", transcript_image_turn(&cwd, PNG, 1))).unwrap();
    let db = sqlx::sqlite::SqlitePoolOptions::new().max_connections(1).connect("sqlite::memory:").await.unwrap();
    sqlx::migrate!("./migrations").run(&db).await.unwrap();
    sqlx::query("INSERT INTO projects (id, name, path, created_at) VALUES ('p1', 'p', ?, 'c')")
        .bind(&cwd)
        .execute(&db)
        .await
        .unwrap();
    let sync = || upsert_session_run_core(&db, "p1", "p", &cwd, &cwd, "s1", "claude", &file, parse_transcript, false, false);
    let check = |id: &str, pictures: &[&[u8]]| {
        let log = std::fs::read_to_string(root.join(format!(".puppeteer/runs/{id}.log"))).unwrap();
        assert!(!log.contains("base64"), "{log}");
        let images = root.join(".puppeteer/runs").join(id).join("images");
        for bytes in pictures {
            let name = hash_name(bytes, "png");
            assert!(log.contains(&format!("\"path\":\"images/{name}\"")), "{log}");
            assert_eq!(std::fs::read(images.join(&name)).unwrap(), *bytes);
        }
        assert_eq!(log.matches(FILE_SOURCE).count(), pictures.len());
        assert_eq!(served_under(&root), [images]);
    };

    // Import: a new run.
    let SyncOutcome::Imported(id) = sync().await.unwrap() else { panic!("imported") };
    check(&id, &[PNG]);

    // The session goes on outside the app: the log is rebuilt.
    let second = [PNG, &b"x"[..]].concat();
    let mut f = std::fs::OpenOptions::new().append(true).open(&file).unwrap();
    std::io::Write::write_all(&mut f, transcript_image_turn(&cwd, &second, 2).as_bytes()).unwrap();
    drop(f);
    let SyncOutcome::Updated(same) = sync().await.unwrap() else { panic!("updated") };
    assert_eq!(same, id);
    check(&id, &[PNG, second.as_slice()]);
}
