use super::*;

#[test]
fn a_prompt_line_carries_its_rewind_turn_when_one_was_taken() {
    let tagged: serde_json::Value = serde_json::from_str(&prompt_log_line("hi", &[], Some(3))).unwrap();
    assert_eq!(tagged, serde_json::json!({ "type": "user", "message": { "role": "user", "content": "hi" }, "turn": 3, "at": crate::runs::turn_marks::TEST_NOW_MS }));
    let plain = prompt_log_line("hi", &[], None);
    assert!(plain.ends_with('\n') && !plain.contains("turn"));
}

#[test]
fn a_steer_line_is_marked_and_never_carries_a_turn() {
    let line = steer_log_line("use tabs", &[]);
    assert!(line.ends_with('\n'));
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(v, serde_json::json!({ "type": "user", "message": { "role": "user", "content": "use tabs" }, "steer": true, "at": crate::runs::turn_marks::TEST_NOW_MS }));
}

#[test]
fn a_steer_the_engine_took_is_logged_from_its_echo() {
    let img = serde_json::json!({ "media_type": "image/png", "data": "AAAA" });
    let echo = serde_json::json!({ "type": "_puppeteer_steered", "text": "use tabs", "images": [img] });
    let images = vec![ImageAttachment { media_type: "image/png".into(), data: "AAAA".into() }];
    assert_eq!(steered_log_line(&echo), steer_log_line("use tabs", &images));
    // A sidecar handed no `images` echoes none (undefined is dropped from the JSON).
    let text_only = serde_json::json!({ "type": "_puppeteer_steered", "text": "use tabs" });
    assert_eq!(steered_log_line(&text_only), steer_log_line("use tabs", &[]));
}
