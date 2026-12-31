//! The `Module::unavailable` mechanism on a made-up registry: no real module is
//! locked off now, and the mechanism must keep working for the next one. A
//! module locked off is off with every prop whatever is stored, and the stored
//! values are kept so that clearing the flag brings the user's choices back.

use super::*;

/// `lab` is locked off; `open` stands for every other module.
static LAB: &[Module] = &[
    Module { id: "lab", default: true, locked: false, unavailable: true, props: &[on("alpha"), off("beta")] },
    Module { id: "open", default: true, locked: false, unavailable: false, props: &[on("gamma"), core("base")] },
];

/// Every `lab` switch stored on, as a machine that used the module before keeps them.
const LAB_ON: &[(&str, &str)] = &[("feature.lab", "true"), ("feature.lab.alpha", "true"), ("feature.lab.beta", "true")];

fn rows(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

#[test]
fn an_unavailable_module_stays_off_whatever_is_stored() {
    let tree = resolve_in(LAB, &rows(LAB_ON));
    let lab = tree.iter().find(|m| m.module == "lab").unwrap();
    assert!(!lab.enabled);
    assert!(lab.unavailable);
    assert!(!lab.locked, "locked means always on: no core chip");
    assert_eq!(lab.props.len(), 2);
    for p in &lab.props {
        assert!(!p.effective, "{}", p.id);
        assert!(p.unavailable, "{}", p.id);
        assert_eq!(p.reason_key, Some("features.reason.unavailable"), "{}", p.id);
        assert_eq!(p.stored, Some(true), "{}: the saved choice is kept", p.id);
    }
    // What `require` and `is_on` read: every gate refuses it.
    for id in ["lab", "lab.alpha", "lab.beta"] {
        assert!(!effective(&tree, id), "{id}");
    }
    // The other module is untouched by the flag.
    let open = tree.iter().find(|m| m.module == "open").unwrap();
    assert!(open.enabled && !open.unavailable);
    assert!(open.props.iter().all(|p| p.effective && !p.unavailable), "{:?}", open.props);
}

#[test]
fn a_backup_with_the_module_on_changes_nothing() {
    // What the hooks compare after an import or a write.
    let (before, after) = (resolve_in(LAB, &HashMap::new()), resolve_in(LAB, &rows(LAB_ON)));
    for id in ["lab", "lab.alpha", "lab.beta"] {
        assert_eq!(effective(&before, id), effective(&after, id), "{id}");
    }
    assert!(turned_off(&before, &after).is_empty() && turned_off(&after, &before).is_empty());
}

#[test]
fn reset_and_the_upgrade_seed_write_no_row_for_it() {
    let defaults = default_rows_in(LAB);
    let lab: Vec<&String> = defaults.keys().filter(|k| k.starts_with("feature.lab")).collect();
    assert!(lab.is_empty(), "{lab:?}");
    assert_eq!(defaults.get("feature.open").map(String::as_str), Some("true"));
    assert_eq!(defaults.get("feature.open.gamma").map(String::as_str), Some("true"));
    assert!(!defaults.contains_key("feature.open.base"), "locked prop");
}

/// `set` writes nothing on a refusal: it returns before `set_setting`.
#[test]
fn set_refuses_it_both_ways_and_writes_nothing() {
    for id in ["lab", "lab.alpha", "lab.beta"] {
        assert_eq!(commands::writable_key(LAB, id), Err(format!("feature is unavailable: {id}")));
    }
    assert_eq!(commands::writable_key(LAB, "open.gamma"), Ok("feature.open.gamma".to_string()));
    assert_eq!(commands::writable_key(LAB, "open"), Ok("feature.open".to_string()));
    assert_eq!(commands::writable_key(LAB, "open.base"), Err("feature is locked: open.base".to_string()));
    assert_eq!(commands::writable_key(LAB, "nope"), Err("unknown feature: nope".to_string()));
}

/// Locking a module off again must change this test on purpose.
#[test]
fn nothing_is_locked_off_in_this_release() {
    let unavailable: Vec<&str> = MODULES.iter().filter(|m| m.unavailable).map(|m| m.id).collect();
    assert!(unavailable.is_empty(), "{unavailable:?}");
}
