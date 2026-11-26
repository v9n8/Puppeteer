//! Which commands a remote desktop may run, kept beside `guard.rs` (that file is over the size
//! ceiling): the typed skill / rule writes.

use super::*;

#[test]
fn skill_and_rule_writes_are_local_only() {
    // The same Library files `library_write` changes, through the typed commands.
    for name in [
        "create_skill",
        "update_skill",
        "delete_skill",
        "import_skill_zip",
        "create_rule",
        "update_rule",
        "delete_rule",
        "import_rule",
    ] {
        assert!(is_local_only_command(name), "{name}");
        assert!(refuses_invoke(BRIDGE_LABEL, name), "{name}");
        assert!(!refuses_invoke("main", name), "{name}");
        assert!(!audited_command(name), "{name}: local only, not an audited remote command");
    }
    // Reading, exporting and switching one on for a project stay remote-callable.
    for name in ["list_skills", "get_skill", "export_skill_zip", "list_rules", "get_rule", "export_rule", "apply_skill", "apply_rule"] {
        assert!(!is_local_only_command(name), "{name}");
    }
    assert!(audited_command("apply_skill") && audited_command("apply_rule"));
}
