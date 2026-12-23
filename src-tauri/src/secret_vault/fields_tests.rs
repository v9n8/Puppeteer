//! Work fields of secret notes: sealed with the title, kept by every re-seal
//! path, set without Reveal (`fields::set_fields`).

use super::*;
use crate::note_work::{NoteWorkPatch, E_PRIORITY, E_STATUS, E_DUE_DATE, E_DUE_TIME, E_TIME_NEEDS_DATE};

const CHEAP: KdfParams = KdfParams { opslimit: 1, memlimit: 64 * 1024 };
const OLD: &str = "2000-01-01T00:00:00+00:00";

fn vault(password: &str) -> (VaultData, Zeroizing<Key>, String) {
    let (h, dek, recovery) = new_header(password, CHEAP).unwrap();
    (VaultData { header: Some(h), ..Default::default() }, dek, recovery)
}

// Characters base64 never uses ('-', '_', '"') keep these from matching ciphertext by chance.
fn work() -> NoteWork {
    NoteWork {
        due_date: Some("2031-07-19".into()),
        due_time: Some("04:44".into()),
        priority: Some(2),
        status: Some("in_progress".into()),
    }
}

fn patch(json: &str) -> NoteWorkPatch {
    serde_json::from_str(json).unwrap()
}

fn listed(data: &VaultData, dek: &Key, id: &str) -> SecretNoteMeta {
    list(data, dek).unwrap().into_iter().find(|m| m.id == id).unwrap()
}

#[test]
fn notes_sealed_before_the_fields_open_with_none() {
    let (mut data, dek, _) = vault("correct horse");
    let vault_id = data.header.clone().unwrap().vault_id;
    let (nonce, ciphertext) = seal(&dek, br#"{"title":"old","content":"body"}"#, &note_aad(&vault_id, "n1")).unwrap();
    let ts = now();
    let note = SealedNote { vault_id, nonce, ciphertext, project_id: None, position: 0, created_at: ts.clone(), updated_at: ts };
    data.notes.insert("n1".into(), note);
    let m = listed(&data, &dek, "n1");
    assert_eq!((m.title.as_str(), m.work), ("old", NoteWork::default()));
    assert_eq!(reveal(&data, &dek, "n1").unwrap(), "body");
    // An old note takes fields like any other.
    let m = set_fields(&mut data, &dek, "n1", &patch(r#"{"status": "todo"}"#)).unwrap();
    assert_eq!(m.work.status.as_deref(), Some("todo"));
    assert_eq!(reveal(&data, &dek, "n1").unwrap(), "body");
}

#[test]
fn set_fields_sets_and_clears_without_the_content() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "very-secret-body", None, NoteWork::default()).unwrap().id;
    data.notes.get_mut(&id).unwrap().updated_at = OLD.into();
    let m = set_fields(
        &mut data,
        &dek,
        &id,
        &patch(r#"{"due_date": "2031-07-19", "due_time": "04:44", "priority": 2, "status": "in_progress"}"#),
    )
    .unwrap();
    assert_eq!(m.work, work());
    assert_ne!(m.updated_at, OLD, "a field change counts as an edit");
    let json = serde_json::to_string(&m).unwrap();
    assert!(!json.contains("\"content\"") && !json.contains("very-secret-body"), "{json}");
    assert_eq!(listed(&data, &dek, &id).work, work());
    assert_eq!(reveal(&data, &dek, &id).unwrap(), "very-secret-body");

    let m = set_fields(&mut data, &dek, &id, &patch(r#"{"priority": null, "status": null}"#)).unwrap();
    assert_eq!((m.work.priority, m.work.status), (None, None));
    assert_eq!(m.work.due_time.as_deref(), Some("04:44"), "absent keys are kept");
    let m = set_fields(&mut data, &dek, &id, &patch(r#"{"due_date": null}"#)).unwrap();
    assert_eq!(m.work, NoteWork::default(), "clearing the date clears the time");
    assert_eq!(listed(&data, &dek, &id).work, NoteWork::default());
}

#[test]
fn an_empty_patch_changes_nothing() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    data.notes.get_mut(&id).unwrap().updated_at = OLD.into();
    let before = data.notes[&id].clone();
    let m = set_fields(&mut data, &dek, &id, &patch("{}")).unwrap();
    assert_eq!((m.work, m.updated_at.as_str()), (work(), OLD));
    assert!(data.notes[&id] == before);
}

#[test]
fn field_values_are_never_in_clear() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, NoteWork::default()).unwrap().id;
    set_fields(&mut data, &dek, &id, &patch(r#"{"due_date": "2031-07-19", "due_time": "04:44", "priority": 2, "status": "in_progress"}"#))
        .unwrap();
    let stored = serde_json::to_string(&data.notes[&id]).unwrap();
    for clear in ["2031-07-19", "\"04:44\"", "in_progress", "\"due_date\"", "\"due_time\"", "\"priority\"", "\"status\""] {
        assert!(!stored.contains(clear), "{clear} in {stored}");
    }
}

#[test]
fn bad_fields_are_refused_and_change_nothing() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    let before = data.notes[&id].clone();
    for (json, err) in [
        (r#"{"due_date": null, "due_time": "08:00"}"#, E_TIME_NEEDS_DATE),
        (r#"{"due_date": "2031-02-30"}"#, E_DUE_DATE),
        (r#"{"due_time": "24:00"}"#, E_DUE_TIME),
        (r#"{"priority": 4}"#, E_PRIORITY),
        (r#"{"status": "blocked"}"#, E_STATUS),
    ] {
        assert_eq!(set_fields(&mut data, &dek, &id, &patch(json)).err().as_deref(), Some(err), "{json}");
        assert!(data.notes[&id] == before, "{json} changed the note");
    }
    assert_eq!(listed(&data, &dek, &id).work, work());
    assert_eq!(set_fields(&mut data, &dek, "missing", &patch("{}")).err().as_deref(), Some(E_NOT_FOUND));
}

#[test]
fn create_takes_fields_and_refuses_bad_ones() {
    let (mut data, dek, _) = vault("correct horse");
    let m = create(&mut data, &dek, "t", "c", Some("p1".into()), work()).unwrap();
    assert_eq!(m.work, work());
    assert_eq!(listed(&data, &dek, &m.id).work, work());
    let bad = NoteWork { priority: Some(4), ..work() };
    assert_eq!(create(&mut data, &dek, "t", "c", None, bad).err().as_deref(), Some(E_PRIORITY));
    let no_date = NoteWork { due_date: None, ..work() };
    assert_eq!(create(&mut data, &dek, "t", "c", None, no_date).err().as_deref(), Some(E_TIME_NEEDS_DATE));
    assert_eq!(data.notes.len(), 1);
}

#[test]
fn update_keeps_the_fields() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    let m = update(&mut data, &dek, &id, "new title", "new body").unwrap();
    assert_eq!((m.title.as_str(), m.work), ("new title", work()));
    assert_eq!(listed(&data, &dek, &id).work, work());
    assert_eq!(reveal(&data, &dek, &id).unwrap(), "new body");
}

#[test]
fn rotate_keeps_the_fields() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    let (new_dek, _) = rotate(&mut data, &dek, "battery staple", CHEAP).unwrap();
    assert_eq!(listed(&data, &new_dek, &id).work, work());
}

#[test]
fn merging_old_notes_keeps_the_fields() {
    let (mut mine, my_dek, _) = vault("mine password");
    let (mut old, old_dek, _) = vault("old password");
    let id = create(&mut old, &old_dek, "o", "o", None, work()).unwrap().id;
    import(&mut mine, old);
    assert_eq!(merge_old(&mut mine, &my_dek, "old password").unwrap(), 1);
    assert_eq!(listed(&mine, &my_dek, &id).work, work());
}

#[test]
fn notes_sealed_before_the_public_flag_read_it_as_off() {
    let (mut data, dek, _) = vault("correct horse");
    let vault_id = data.header.clone().unwrap().vault_id;
    let plain = br#"{"title":"old","content":"body","due_date":"2031-07-19"}"#;
    let (nonce, ciphertext) = seal(&dek, plain, &note_aad(&vault_id, "n1")).unwrap();
    let ts = now();
    let note = SealedNote { vault_id, nonce, ciphertext, project_id: None, position: 0, created_at: ts.clone(), updated_at: ts };
    data.notes.insert("n1".into(), note);
    let m = listed(&data, &dek, "n1");
    assert!(!m.public_reminder);
    assert_eq!(m.work.due_date.as_deref(), Some("2031-07-19"));
    assert!(set_public_reminder(&mut data, &dek, "n1", true).unwrap().public_reminder);
    assert_eq!(reveal(&data, &dek, "n1").unwrap(), "body");
}

#[test]
fn the_public_flag_is_sealed_and_never_in_clear() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    assert!(!listed(&data, &dek, &id).public_reminder, "off by default");
    let m = set_public_reminder(&mut data, &dek, &id, true).unwrap();
    assert!(m.public_reminder && listed(&data, &dek, &id).public_reminder);
    let stored = serde_json::to_string(&data).unwrap();
    assert!(!stored.contains("public_reminder"), "{stored}");
    // The sealed part always carries the key, so its length does not say whether it was set.
    let off = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    let len = |id: &str| data.notes[id].ciphertext.len();
    assert!(len(&id).abs_diff(len(&off)) <= 4, "{} vs {}", len(&id), len(&off));
}

#[test]
fn setting_the_same_public_flag_changes_nothing() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    data.notes.get_mut(&id).unwrap().updated_at = OLD.into();
    let before = data.notes[&id].clone();
    let m = set_public_reminder(&mut data, &dek, &id, false).unwrap();
    assert_eq!((m.public_reminder, m.updated_at.as_str()), (false, OLD));
    assert!(data.notes[&id] == before);
    let m = set_public_reminder(&mut data, &dek, &id, true).unwrap();
    assert_ne!(m.updated_at, OLD, "a change counts as an edit");
    assert_eq!(set_public_reminder(&mut data, &dek, "missing", true).err().as_deref(), Some(E_NOT_FOUND));
}

#[test]
fn every_re_seal_keeps_the_public_flag() {
    let (mut data, dek, _) = vault("correct horse");
    let id = create(&mut data, &dek, "t", "c", None, work()).unwrap().id;
    set_public_reminder(&mut data, &dek, &id, true).unwrap();
    assert!(update(&mut data, &dek, &id, "new title", "new body").unwrap().public_reminder);
    assert!(set_fields(&mut data, &dek, &id, &patch(r#"{"priority": 1}"#)).unwrap().public_reminder);
    set_project(&mut data, &id, Some("p1".into())).unwrap();
    assert!(listed(&data, &dek, &id).public_reminder);
    let (new_dek, _) = rotate(&mut data, &dek, "battery staple", CHEAP).unwrap();
    assert!(listed(&data, &new_dek, &id).public_reminder);
    assert_eq!(reveal(&data, &new_dek, &id).unwrap(), "new body");

    let (mut mine, my_dek, _) = vault("mine password");
    import(&mut mine, data);
    assert_eq!(merge_old(&mut mine, &my_dek, "battery staple").unwrap(), 1);
    assert!(listed(&mine, &my_dek, &id).public_reminder);
}

#[test]
fn regular_note_fields_have_no_public_flag() {
    // The flag is a secret note's own: the work fields shared with regular notes stay as they were.
    let json = serde_json::to_value(work()).unwrap();
    let keys: Vec<&String> = json.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["due_date", "due_time", "priority", "status"]);
}
