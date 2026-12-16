use super::*;
use serde_json::json;
use tauri_plugin_updater::RemoteRelease;

fn item_json(kind: &str, en: &str, vi: &str) -> Value {
    json!({ "kind": kind, "en": en, "vi": vi })
}

fn manifest_with(notes: Value) -> Value {
    json!({ "version": "2.4.0", NOTES_KEY: notes })
}

fn notes_with(items: Vec<Value>) -> Value {
    json!({ "date": "2026-12-20", "items": items })
}

#[test]
fn valid_notes_are_read_in_order() {
    let raw = manifest_with(notes_with(vec![
        item_json("fixed", "  A fix  ", "Sửa"),
        item_json("added", "New", "Mới"),
        item_json("improved", "Better", "Tốt hơn"),
        item_json("changed", "Other", "Khác"),
    ]));
    let notes = notes_from_manifest(&raw).unwrap();
    assert_eq!(notes.date, "2026-12-20");
    let kinds: Vec<NoteKind> = notes.items.iter().map(|i| i.kind).collect();
    assert_eq!(kinds, [NoteKind::Fixed, NoteKind::Added, NoteKind::Improved, NoteKind::Changed]);
    assert_eq!(notes.items[0].en, "A fix", "texts are trimmed");
    assert_eq!(notes.items[0].vi, "Sửa");
}

#[test]
fn extra_keys_in_an_item_are_dropped() {
    let mut extra = item_json("fixed", "A", "B");
    extra["html"] = json!("<b>x</b>");
    extra["version"] = json!("9.9.9");
    let notes = notes_from_manifest(&manifest_with(notes_with(vec![extra]))).unwrap();
    assert_eq!(notes.items, [NoteItem { kind: NoteKind::Fixed, en: "A".into(), vi: "B".into() }]);
    assert_eq!(serde_json::to_value(&notes.items[0]).unwrap(), item_json("fixed", "A", "B"));
}

#[test]
fn absent_null_or_off_shape_notes_are_none() {
    assert_eq!(notes_from_manifest(&json!({ "version": "2.4.0" })), None);
    for notes in [
        Value::Null,
        json!("Fixed things"),
        json!(42),
        json!([item_json("fixed", "A", "B")]),
        json!({ "items": [item_json("fixed", "A", "B")] }),
        json!({ "date": "20-12-2026", "items": [item_json("fixed", "A", "B")] }),
        json!({ "date": "2026-12-2x", "items": [item_json("fixed", "A", "B")] }),
        json!({ "date": "2026-12-20" }),
        json!({ "date": "2026-12-20", "items": "A" }),
        notes_with(vec![]),
        notes_with(vec![json!("A")]),
        notes_with(vec![item_json("security", "A", "B")]),
        notes_with(vec![item_json("Fixed", "A", "B")]),
        notes_with(vec![json!({ "kind": "fixed", "en": "A" })]),
        notes_with(vec![json!({ "kind": "fixed", "en": "A", "vi": 1 })]),
        notes_with(vec![item_json("fixed", "   ", "B")]),
        notes_with(vec![item_json("fixed", "A", "")]),
        // One bad item drops the whole notes, not only that item.
        notes_with(vec![item_json("fixed", "A", "B"), item_json("unknown", "C", "D")]),
    ] {
        assert_eq!(notes_from_manifest(&manifest_with(notes.clone())), None, "{notes}");
    }
}

#[derive(Clone, Default)]
struct Lines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Lines {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Lines {
    fn invalid(&self) -> usize {
        String::from_utf8_lossy(&self.0.lock().unwrap()).lines().filter(|l| l.contains("update_notes_invalid")).count()
    }
}

/// Every manifest published before the notes existed has none: that is not worth a warning,
/// which would hide the real ones. Invalid notes still warn.
#[test]
fn only_invalid_notes_are_logged() {
    let lines = Lines::default();
    let writer = lines.clone();
    let subscriber = tracing_subscriber::fmt().with_ansi(false).with_writer(move || writer.clone()).finish();
    // A parallel test without a subscriber can switch the callsite off for good; a second
    // registered dispatcher makes its interest the union (see `runs::broker::exec::tests`).
    let _second = tracing::Dispatch::new(tracing::subscriber::NoSubscriber::default());
    let _guard = tracing::subscriber::set_default(subscriber);
    tracing::callsite::rebuild_interest_cache();

    assert_eq!(notes_from_manifest(&json!({ "version": "2.4.0" })), None);
    assert_eq!(notes_from_manifest(&manifest_with(Value::Null)), None);
    assert_eq!(lines.invalid(), 0, "absent notes are not logged");

    assert_eq!(notes_from_manifest(&manifest_with(json!("Fixed things"))), None);
    assert_eq!(lines.invalid(), 1, "invalid notes are");
}

#[test]
fn item_count_cap() {
    let items = |n: usize| (0..n).map(|i| item_json("fixed", &format!("A{i}"), "B")).collect::<Vec<_>>();
    assert_eq!(notes_from_manifest(&manifest_with(notes_with(items(MAX_ITEMS)))).unwrap().items.len(), MAX_ITEMS);
    assert_eq!(notes_from_manifest(&manifest_with(notes_with(items(MAX_ITEMS + 1)))), None);
}

#[test]
fn text_length_cap_counts_characters_not_bytes() {
    let at = "ế".repeat(MAX_CHARS);
    let over = "ế".repeat(MAX_CHARS + 1);
    let notes = notes_from_manifest(&manifest_with(notes_with(vec![item_json("fixed", &at, &at)]))).unwrap();
    assert_eq!(notes.items[0].vi.chars().count(), MAX_CHARS);
    assert_eq!(notes_from_manifest(&manifest_with(notes_with(vec![item_json("fixed", &over, "B")]))), None);
    assert_eq!(notes_from_manifest(&manifest_with(notes_with(vec![item_json("fixed", "A", &over)]))), None);
    // Surrounding blanks do not count.
    let padded = format!("  {at}  ");
    assert!(notes_from_manifest(&manifest_with(notes_with(vec![item_json("fixed", &padded, "B")]))).is_some());
}

/// Notes whose compact JSON is exactly `size` bytes, every item and text within its own cap.
fn notes_of_size(size: usize) -> Value {
    let wide = "€".repeat(MAX_CHARS); // 3 bytes per character
    let mut items: Vec<Value> = (0..40).map(|_| item_json("fixed", "a", &wide)).collect();
    let len = |items: &Vec<Value>| serde_json::to_vec(&notes_with(items.clone())).unwrap().len();
    assert!(len(&items) < size, "base already over {size}");
    // Fill the `en` texts with ASCII until the total is exact.
    let mut i = 0;
    while len(&items) < size {
        let missing = size - len(&items);
        let en = items[i]["en"].as_str().unwrap().to_string();
        let room = MAX_CHARS - en.chars().count();
        items[i]["en"] = json!(format!("{en}{}", "a".repeat(missing.min(room))));
        i += 1;
    }
    let notes = notes_with(items);
    assert_eq!(serde_json::to_vec(&notes).unwrap().len(), size);
    notes
}

#[test]
fn size_cap_at_limit_and_one_over() {
    assert!(notes_from_manifest(&manifest_with(notes_of_size(MAX_BYTES))).is_some());
    assert_eq!(notes_from_manifest(&manifest_with(notes_of_size(MAX_BYTES + 1))), None);
}

/// `latest.json` as the release workflow writes it before this change.
fn old_manifest() -> Value {
    let platform = |file: &str, sig: &str| {
        json!({ "signature": sig, "url": format!("https://github.com/v9n8/Puppeteer/releases/download/v2.4.0/{file}") })
    };
    json!({
        "version": "2.4.0",
        "pub_date": "2026-12-20T10:00:00Z",
        "platforms": {
            "darwin-aarch64": platform("Puppeteer.app.tar.gz", "c2lnLWFwcA=="),
            "darwin-x86_64": platform("Puppeteer.app.tar.gz", "c2lnLWFwcA=="),
            "windows-x86_64": platform("Puppeteer_2.4.0_x64-setup.exe", "c2lnLW5zaXM="),
            "windows-x86_64-nsis": platform("Puppeteer_2.4.0_x64-setup.exe", "c2lnLW5zaXM="),
            "windows-x86_64-msi": platform("Puppeteer_2.4.0_x64_en-US.msi", "c2lnLW1zaQ=="),
            "linux-x86_64": platform("Puppeteer_2.4.0_amd64.AppImage", "c2lnLWFp"),
            "linux-x86_64-appimage": platform("Puppeteer_2.4.0_amd64.AppImage", "c2lnLWFp"),
            "linux-x86_64-deb": platform("Puppeteer_2.4.0_amd64.deb", "c2lnLWRlYg=="),
        }
    })
}

/// The plugin build of today (2.12.0) reads a manifest with the notes key exactly as one
/// without it: same version, and the same package and signature for every platform.
#[test]
fn the_updater_reads_old_and_new_manifests_alike() {
    let old = old_manifest();
    let mut new = old.clone();
    new[NOTES_KEY] = notes_with(vec![item_json("fixed", "A", "B")]);

    let old_release: RemoteRelease = serde_json::from_value(old.clone()).unwrap();
    let new_release: RemoteRelease = serde_json::from_value(new.clone()).unwrap();
    assert_eq!(old_release.version, new_release.version);
    assert_eq!(new_release.version.to_string(), "2.4.0");
    assert_eq!(old_release.notes, None);
    assert_eq!(new_release.notes, None, "the plugin's own string notes stay unused");
    assert_eq!(old_release.pub_date, new_release.pub_date);
    for target in old["platforms"].as_object().unwrap().keys() {
        assert_eq!(old_release.download_url(target).unwrap(), new_release.download_url(target).unwrap(), "{target}");
        assert_eq!(old_release.signature(target).unwrap(), new_release.signature(target).unwrap(), "{target}");
    }
    assert_eq!(notes_from_manifest(&old), None);
    assert!(notes_from_manifest(&new).is_some());

    // Invalid notes never stop the release from parsing.
    new[NOTES_KEY] = json!("<script>");
    let bad_notes: RemoteRelease = serde_json::from_value(new.clone()).unwrap();
    assert_eq!(bad_notes.version, old_release.version);
    assert_eq!(notes_from_manifest(&new), None);
}

/// No offer without a valid version or a package for this platform, whatever the notes say.
#[test]
fn an_invalid_version_or_a_missing_platform_is_no_offer() {
    let mut bad_version = old_manifest();
    bad_version["version"] = json!("two.four");
    bad_version[NOTES_KEY] = notes_with(vec![item_json("fixed", "A", "B")]);
    assert!(serde_json::from_value::<RemoteRelease>(bad_version).is_err());

    let mut no_platform = old_manifest();
    no_platform["platforms"].as_object_mut().unwrap().remove("linux-x86_64-deb");
    no_platform[NOTES_KEY] = notes_with(vec![item_json("fixed", "A", "B")]);
    let release: RemoteRelease = serde_json::from_value(no_platform).unwrap();
    assert!(release.download_url("linux-x86_64-deb").is_err());
    assert!(release.signature("linux-x86_64-deb").is_err());
    assert!(release.download_url("linux-x86_64-appimage").is_ok());
}
