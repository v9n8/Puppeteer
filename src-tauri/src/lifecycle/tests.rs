use std::time::{Duration, Instant};

use super::intent::*;
use super::quit_flow::{Answer, Begin, QuitFlow};
use super::{CloseMarks, MARK_TTL};
use crate::commands::app_menu_scope::{MenuOs, MAIN_LABEL};
use crate::remote::ipc::BRIDGE_LABEL;

const OSES: [MenuOs; 3] = [MenuOs::MacOs, MenuOs::Windows, MenuOs::Linux];
const DETACHED: [&str; 3] = ["session-x", "settings", "remote-desktop"];
const TTL: Duration = Duration::from_secs(60);

fn labels(names: &[&str]) -> Vec<String> {
    names.iter().map(|s| s.to_string()).collect()
}

// ── close_action ────────────────────────────────────────────────────────────

#[test]
fn a_confirmed_exit_lets_every_close_through() {
    for os in OSES {
        for label in [MAIN_LABEL, BRIDGE_LABEL].into_iter().chain(DETACHED) {
            for source in [CloseSource::Native, CloseSource::App] {
                for guarded in [false, true] {
                    assert_eq!(
                        close_action(label, os, source, true, guarded),
                        CloseAction::Allow,
                        "{label} {os:?} {source:?} guarded={guarded}"
                    );
                }
            }
        }
    }
}

#[test]
fn macos_closes_never_quit() {
    for label in [MAIN_LABEL, BRIDGE_LABEL].into_iter().chain(DETACHED) {
        for source in [CloseSource::Native, CloseSource::App] {
            for guarded in [false, true] {
                assert_ne!(
                    close_action(label, MenuOs::MacOs, source, false, guarded),
                    CloseAction::Quit,
                    "{label} {source:?}"
                );
            }
        }
    }
}

#[test]
fn macos_close_hides_main_and_asks_a_guarded_window() {
    for source in [CloseSource::Native, CloseSource::App] {
        let os = MenuOs::MacOs;
        assert_eq!(close_action(MAIN_LABEL, os, source, false, false), CloseAction::HideMain);
        assert_eq!(close_action("settings", os, source, false, true), CloseAction::AskGuard);
        assert_eq!(close_action("session-x", os, source, false, false), CloseAction::Allow);
    }
}

#[test]
fn native_close_off_macos_quits_from_main_and_any_detached_window() {
    for os in [MenuOs::Windows, MenuOs::Linux] {
        for label in [MAIN_LABEL].into_iter().chain(DETACHED) {
            for guarded in [false, true] {
                assert_eq!(
                    close_action(label, os, CloseSource::Native, false, guarded),
                    CloseAction::Quit,
                    "{label} {os:?} guarded={guarded}"
                );
            }
        }
    }
}

#[test]
fn the_background_bridge_never_quits() {
    assert!(is_utility_window(BRIDGE_LABEL));
    for os in OSES {
        for source in [CloseSource::Native, CloseSource::App] {
            assert_eq!(close_action(BRIDGE_LABEL, os, source, false, false), CloseAction::Allow);
        }
    }
}

#[test]
fn app_initiated_closes_never_quit() {
    for os in OSES {
        assert_eq!(close_action(MAIN_LABEL, os, CloseSource::App, false, false), CloseAction::HideMain);
        assert_eq!(close_action("settings", os, CloseSource::App, false, true), CloseAction::AskGuard);
        for label in DETACHED {
            assert_eq!(close_action(label, os, CloseSource::App, false, false), CloseAction::Allow);
        }
    }
}

// ── close marks ─────────────────────────────────────────────────────────────

#[test]
fn a_mark_is_taken_once() {
    let now = Instant::now();
    let mut marks = CloseMarks::default();
    marks.mark("session-x", now);
    assert!(!marks.take("other", now));
    assert!(marks.take("session-x", now + Duration::from_millis(5)));
    assert!(!marks.take("session-x", now + Duration::from_millis(6)));
}

#[test]
fn a_stale_mark_reads_as_a_native_close() {
    let now = Instant::now();
    let mut marks = CloseMarks::default();
    marks.mark("session-x", now);
    assert!(!marks.take("session-x", now + MARK_TTL));
}

#[test]
fn forget_drops_the_mark() {
    let now = Instant::now();
    let mut marks = CloseMarks::default();
    marks.mark("session-x", now);
    marks.forget("session-x");
    assert!(!marks.take("session-x", now));
}

// ── quit flow ───────────────────────────────────────────────────────────────

#[test]
fn no_guarded_window_runs_the_policy_at_once() {
    let mut flow = QuitFlow::default();
    assert_eq!(flow.begin(vec![], Instant::now(), TTL), Begin::RunPolicy);
    assert!(matches!(flow, QuitFlow::Idle));
}

#[test]
fn a_repeat_while_asking_only_raises_the_open_check() {
    let now = Instant::now();
    let mut flow = QuitFlow::default();
    let asked = flow.begin(labels(&["settings", "secret-notes"]), now, TTL);
    assert_eq!(asked, Begin::Ask(labels(&["settings", "secret-notes"])));
    let again = flow.begin(labels(&["settings", "secret-notes"]), now + Duration::from_secs(1), TTL);
    assert_eq!(again, Begin::Ignore(Some("secret-notes".into())));
}

#[test]
fn a_stale_check_is_asked_again() {
    let now = Instant::now();
    let mut flow = QuitFlow::default();
    flow.begin(labels(&["settings"]), now, TTL);
    assert_eq!(flow.begin(labels(&["settings"]), now + TTL, TTL), Begin::Ask(labels(&["settings"])));
}

#[test]
fn a_no_cancels_the_quit() {
    let mut flow = QuitFlow::default();
    flow.begin(labels(&["settings", "secret-notes"]), Instant::now(), TTL);
    assert_eq!(flow.answer("settings", false), Answer::Cancelled);
    assert!(matches!(flow, QuitFlow::Idle));
    // The other window's later answer belongs to no open check.
    assert_eq!(flow.answer("secret-notes", true), Answer::Ignore);
}

#[test]
fn every_yes_runs_the_policy() {
    let mut flow = QuitFlow::default();
    flow.begin(labels(&["settings", "secret-notes"]), Instant::now(), TTL);
    assert_eq!(flow.answer("settings", true), Answer::Wait);
    assert_eq!(flow.answer("settings", true), Answer::Ignore, "answered twice");
    assert_eq!(flow.answer("secret-notes", true), Answer::RunPolicy);
    assert!(matches!(flow, QuitFlow::Idle));
}

#[test]
fn an_answer_from_a_window_not_asked_is_ignored() {
    let mut flow = QuitFlow::default();
    assert_eq!(flow.answer("settings", true), Answer::Ignore, "nothing open");
    flow.begin(labels(&["settings"]), Instant::now(), TTL);
    assert_eq!(flow.answer("session-x", false), Answer::Ignore);
    assert!(matches!(flow, QuitFlow::LeaveCheck { .. }));
}

#[test]
fn the_last_waiting_window_going_away_runs_the_policy() {
    let mut flow = QuitFlow::default();
    flow.begin(labels(&["settings", "secret-notes"]), Instant::now(), TTL);
    assert_eq!(flow.forget("settings"), Answer::Wait);
    assert_eq!(flow.forget("secret-notes"), Answer::RunPolicy);
    assert_eq!(flow.forget("secret-notes"), Answer::Ignore);
}

// ── menu and tray ───────────────────────────────────────────────────────────

#[test]
fn quit_gets_cmd_q_on_macos_only() {
    assert_eq!(menu_role("quit", MenuOs::MacOs), RoleItem::Quit { accelerator: Some("Cmd+Q") });
    for os in [MenuOs::Windows, MenuOs::Linux] {
        assert_eq!(menu_role("quit", os), RoleItem::Quit { accelerator: None }, "{os:?}");
    }
}

#[test]
fn close_window_is_native_on_macos_and_an_app_item_elsewhere() {
    assert_eq!(menu_role("closeWindow", MenuOs::MacOs), RoleItem::Native);
    for os in [MenuOs::Windows, MenuOs::Linux] {
        assert_eq!(menu_role("closeWindow", os), RoleItem::CloseWindow, "{os:?}");
    }
    for os in OSES {
        assert_eq!(menu_role("copy", os), RoleItem::Native);
    }
}

#[test]
fn quit_and_close_window_clicks_map_to_lifecycle_intents() {
    assert_eq!(click_intent(APP_QUIT_ID), ClickIntent::Quit);
    assert_eq!(click_intent(TRAY_QUIT_ID), ClickIntent::Quit);
    assert_eq!(click_intent(CLOSE_WINDOW_ID), ClickIntent::HideMain);
    assert_eq!(click_intent("go./settings"), ClickIntent::Other);
    assert_eq!(click_intent("tray:win:main"), ClickIntent::Other);
}

#[test]
fn dock_click_brings_back_a_hidden_or_minimized_main() {
    assert!(reopen_shows_main(false, true), "main hidden, another window visible");
    assert!(reopen_shows_main(true, false), "everything minimized");
    assert!(!reopen_shows_main(true, true));
}

// ── source scans ────────────────────────────────────────────────────────────

/// `src` without comment lines and without an inline `mod tests { … }`.
fn code(src: &str) -> String {
    src.split("#[cfg(test)]\nmod tests {")
        .next()
        .unwrap()
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn webviews_cannot_close_a_window_directly() {
    let caps: serde_json::Value =
        serde_json::from_str(include_str!("../../capabilities/default.json")).unwrap();
    let perms: Vec<&str> = caps["permissions"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p.as_str())
        .collect();
    assert!(!perms.contains(&"core:window:allow-close"), "use the close_window command");
    assert!(perms.contains(&"core:window:allow-destroy"), "guarded windows destroy themselves");
}

#[test]
fn quit_and_menu_paths_never_close_a_window() {
    for (file, src) in [
        ("lib.rs", include_str!("../lib.rs")),
        ("app_menu.rs", include_str!("../commands/app_menu.rs")),
        ("tray.rs", include_str!("../commands/tray.rs")),
        ("procs/quit.rs", include_str!("../procs/quit.rs")),
    ] {
        assert!(!code(src).contains(".close()"), "{file} closes a window; use lifecycle");
    }
}

#[test]
fn a_new_quit_asks_the_guarded_windows_without_raising_them() {
    // A guarded window with nothing unsaved answers at once; only one about to
    // prompt raises itself (JS side), so a quit never pops up a clean Settings.
    let src = code(include_str!("mod.rs"));
    let body = &src[src.find("pub fn request_app_quit(").unwrap()..];
    let arm = &body[body.find("Begin::Ask(labels) =>").expect("the Ask arm")..];
    let arm = &arm[..arm.find("Begin::RunPolicy").unwrap()];
    assert!(arm.contains("send_leave_check(app, &label, \"quit\")"));
    assert!(!arm.contains("raise_window("), "Begin::Ask must not raise");
    let ignore = &body[body.find("Begin::Ignore(raise) =>").expect("the Ignore arm")..];
    let ignore = &ignore[..ignore.find("Begin::Ask").unwrap()];
    assert!(ignore.contains("raise_window("), "a repeat raises the open question");
}

#[test]
fn an_app_quit_drops_an_unconfirmed_update_handover_only() {
    // A confirmed quit's handover is under way: dropping it would leave the
    // app neither restarted nor exited. A repeat that only raises the open
    // question never reaches `policy::request_quit`, yet it is still an
    // ordinary quit, so the drop comes before that early return.
    let src = code(include_str!("mod.rs"));
    let body = &src[src.find("pub fn request_app_quit(").unwrap()..];
    let body = &body[..body.find("\n}").unwrap()];
    let confirmed = body.find("if policy::is_confirmed(app) {").expect("the confirmed return");
    let drop = body.find("policy::handover::drop_for_quit(app);").expect("request_app_quit drops the handover");
    let pending = body.find("if policy::is_pending(app) {").expect("the pending return");
    assert!(confirmed < drop, "a confirmed quit keeps its handover");
    assert!(drop < pending, "a repeat while asked still drops it");
    assert!(body[confirmed..drop].contains("return;"), "the confirmed check returns before the drop");
}

#[test]
fn the_only_close_is_in_close_internal_after_the_mark() {
    let src = code(include_str!("mod.rs"));
    assert_eq!(src.matches(".close()").count(), 1);
    let body = &src[src.find("pub fn close_internal(").unwrap()..];
    let body = &body[..body.find("\n}").unwrap()];
    let mark = body.find(".mark(").expect("close_internal marks the label");
    let close = body.find(".close()").expect("the close is in close_internal");
    assert!(mark < close, "mark before the close");
}
