//! Feature toggles: the module → prop registry (report §4.2–4.3) and its pure
//! resolution.
//!
//! - [`MODULES`]: the one declaration of every module and prop — fresh-install
//!   default, lock, dependencies, legacy key. The frontend keeps no defaults.
//! - [`resolve`]: stored `settings` rows → the effective tree (no DB access).
//! - `commands`: the Tauri commands (`get_features`, `set_feature`,
//!   `reset_features`); [`apply`]: what runs after a switch is written;
//!   [`seed`]: the one-time startup seed (fresh install vs upgrade).
//!
//! Storage: rows `feature.<module>` / `feature.<module>.<prop>` of the
//! `settings` table, or the prop's legacy key when it has one. A prop id may
//! itself contain dots (`selection.translate`), so a key is mapped back to its
//! entry by matching the registry ([`owner`]), never by splitting on `.`.
//! Values follow the existing switches: only an explicit `"false"` is off.

pub mod apply;
pub mod commands;
#[cfg(test)]
mod ids_tests;
pub mod seed;
#[cfg(test)]
mod unavailable_tests;

use crate::db::Db;
use serde::Serialize;
use std::collections::HashMap;

pub const PREFIX: &str = "feature.";

pub struct Module {
    pub id: &'static str,
    /// Fresh-install value. An upgrade keeps everything on (seeded at startup), except a module that is off by default.
    pub default: bool,
    /// Core: shown but always on.
    pub locked: bool,
    /// Locked off for this release: off with every prop whatever is stored,
    /// refused by `set_feature`, skipped by reset and the upgrade seed. Stored
    /// values are kept, so clearing the flag brings the user's choices back.
    pub unavailable: bool,
    pub props: &'static [Prop],
}

pub struct Prop {
    /// Local to its module; may contain dots.
    pub id: &'static str,
    pub default: bool,
    pub locked: bool,
    /// Full ids (`module.prop`) this prop works best with. A missing one does
    /// not turn the prop off; it runs degraded.
    pub depends_on: &'static [&'static str],
    /// Pre-registry `settings` key the prop reads and writes instead of
    /// `feature.<module>.<prop>`.
    pub legacy_key: Option<&'static str>,
    /// A feature that came after the registry and stays off until the user
    /// turns it on: the upgrade seed, which keeps what the user already had
    /// on, leaves it at its default.
    pub opt_in: bool,
}

const fn on(id: &'static str) -> Prop {
    Prop { id, default: true, locked: false, depends_on: &[], legacy_key: None, opt_in: false }
}

const fn off(id: &'static str) -> Prop {
    Prop { id, default: false, locked: false, depends_on: &[], legacy_key: None, opt_in: false }
}

const fn opt_in(id: &'static str) -> Prop {
    Prop { opt_in: true, ..off(id) }
}

const fn core(id: &'static str) -> Prop {
    Prop { id, default: true, locked: true, depends_on: &[], legacy_key: None, opt_in: false }
}

/// Every switch the app knows. A new feature registers its prop in the task
/// that builds it, which may come before the code the switch turns off.
pub static MODULES: &[Module] = &[
    Module {
        id: "sessions",
        default: true,
        locked: true,
        unavailable: false,
        props: &[
            core("core"),
            on("mirror_claude"),
            on("mirror_codex"),
            on("cross_session_search"),
            on("rewind"),
            // Steer (D4-06): send instructions into the turn in flight.
            on("steer"),
            // Flag board (V3-22): the Board screen and its sidebar entry.
            on("board"),
            // Name a slash-command session with the side-task engine (`runs::slash_title`).
            on("ai_title"),
            // Keep AI traces out of a run's commits, pushes, PRs and comments (`ai_trace_hooks`).
            on("ai_trace_guard"),
        ],
    },
    Module {
        id: "text_tools",
        default: true,
        locked: false,
        unavailable: false,
        props: &[
            on("find_in_page"),
            on("selection.quote"),
            on("selection.translate"),
            on("selection.copy_md"),
            Prop { depends_on: &["productivity.notes"], ..on("selection.save_note") },
        ],
    },
    Module {
        id: "library",
        default: true,
        locked: true,
        unavailable: false,
        props: &[
            core("skills"),
            core("rules"),
            core("mcp"),
            on("groups"),
            on("instruction_checks"),
            on("agents"),
            on("commands"),
            Prop { legacy_key: Some("mcp_builtin_puppeteer_enabled"), ..on("builtin_mcp_puppeteer") },
            // Writes into HOME, which the CLIs outside Puppeteer read too.
            opt_in("skills_global"),
            on("import_external"),
            // `code_index` tool of the built-in MCP: reads the project's sources.
            on("code_index"),
        ],
    },
    Module {
        id: "orchestration",
        default: true,
        locked: false,
        unavailable: false,
        props: &[
            on("conductor"),
            // Only workers of a conductor get a worktree.
            Prop { depends_on: &["orchestration.conductor"], ..on("conductor_worktree") },
            // Starts agent runs while nobody is at the machine: opt-in.
            opt_in("schedules"),
            // Reads a declaration from the repo and stops processes: opt-in.
            opt_in("dev_servers"),
        ],
    },
    Module {
        id: "code_hosting",
        default: true,
        locked: false,
        unavailable: false,
        // Reads every account's GitHub notifications, and needs a scope of its own: opt-in.
        props: &[core("issue_pr_runs"), on("pr_inbox"), opt_in("mentions")],
    },
    Module {
        id: "productivity",
        default: true,
        locked: false,
        unavailable: false,
        props: &[
            on("notes"),
            Prop { depends_on: &["integrations.google"], ..off("calendar") },
            // Moved here from the old `security` module: the legacy key keeps
            // the value users already saved.
            Prop { legacy_key: Some("feature.security.secret_vault"), ..off("secret_vault") },
        ],
    },
    Module {
        id: "integrations",
        default: true,
        locked: false,
        unavailable: false,
        props: &[
            // The `google` MCP also needs `mcp_builtin_google_enabled` (MCP page
            // switch); pointing the prop at it would drop the account with the MCP.
            off("google"),
        ],
    },
    Module {
        id: "infra_access",
        default: true,
        locked: false,
        unavailable: false,
        props: &[off("vps"), off("aws"), off("azure")],
    },
    Module {
        id: "remote",
        // Beta: needs a relay the user hosts. Off until the user turns it on;
        // the module switch alone is enough, as Remote Control is on inside it.
        default: false,
        locked: false,
        unavailable: false,
        props: &[on("remote_control"), on("web_push")],
    },
    Module {
        id: "usage",
        default: true,
        locked: false,
        unavailable: false,
        props: &[on("stats"), on("context_meter"), on("budget_guard")],
    },
    Module {
        // The viewer itself is core; its props are what runs beside it.
        id: "files",
        default: true,
        locked: true,
        unavailable: false,
        // Quick Look runs the system `qlmanage` (macOS only).
        props: &[on("quicklook")],
    },
    Module {
        id: "app",
        default: true,
        locked: false,
        unavailable: false,
        props: &[
            on("auto_update"),
            on("whats_new"),
            on("command_palette"),
            on("storage_cleanup"),
            on("keep_awake"),
            // Holds sleep off before each scheduled run, also while you are away: opt-in.
            Prop { depends_on: &["orchestration.schedules"], ..opt_in("keep_awake_schedules") },
            on("disk_space_warning"),
        ],
    },
];

impl Module {
    pub fn key(&self) -> String {
        format!("{PREFIX}{}", self.id)
    }
}

impl Prop {
    pub fn key(&self, module: &Module) -> String {
        match self.legacy_key {
            Some(k) => k.to_string(),
            None => format!("{PREFIX}{}.{}", module.id, self.id),
        }
    }
}

/// The registry entry stored under `key`: a module (prop `None`) or one of its
/// props. `None` for any key the registry does not own.
pub fn owner(key: &str) -> Option<(&'static Module, Option<&'static Prop>)> {
    MODULES.iter().find_map(|m| {
        if key == m.key() {
            return Some((m, None));
        }
        m.props.iter().find(|p| key == p.key(m)).map(|p| (m, Some(p)))
    })
}

/// The registry entry of a full id: a module (`productivity`, prop `None`) or
/// one of its props (`text_tools.selection.translate`).
pub fn entry(id: &str) -> Option<(&'static Module, Option<&'static Prop>)> {
    entry_in(MODULES, id)
}

/// [`entry`] over any registry, so the `unavailable` rule can be tested on a
/// made-up one.
pub(crate) fn entry_in(modules: &'static [Module], id: &str) -> Option<(&'static Module, Option<&'static Prop>)> {
    modules.iter().find_map(|m| {
        if id == m.id {
            return Some((m, None));
        }
        let prop = id.strip_prefix(m.id)?.strip_prefix('.')?;
        m.props.iter().find(|p| p.id == prop).map(|p| (m, Some(p)))
    })
}

/// The fresh-install value of every switch that can be turned off, as the rows
/// `reset_features` writes (and the upgrade seed turns on). An unavailable
/// module gets none: its stored values wait for it. Legacy keys
/// (`mcp_builtin_puppeteer_enabled`) get an explicit value too, under their
/// own key.
pub fn default_rows() -> HashMap<String, String> {
    default_rows_in(MODULES)
}

fn default_rows_in(modules: &[Module]) -> HashMap<String, String> {
    modules
        .iter()
        .filter(|m| !m.unavailable)
        .flat_map(|m| {
            let module = (!m.locked).then(|| (m.key(), m.default));
            let props = m.props.iter().filter(|p| !p.locked).map(move |p| (p.key(m), p.default));
            module.into_iter().chain(props)
        })
        .map(|(k, v)| (k, v.to_string()))
        .collect()
}

/// Full ids that are on in `before` and off in `after`: modules, then props.
pub fn turned_off(before: &[ModuleState], after: &[ModuleState]) -> Vec<String> {
    let modules = before
        .iter()
        .zip(after)
        .filter(|(b, a)| b.enabled && !a.enabled)
        .map(|(_, a)| a.module.to_string());
    let props = before
        .iter()
        .zip(after)
        .flat_map(|(b, a)| b.props.iter().zip(&a.props))
        .filter(|(b, a)| b.effective && !a.effective)
        .map(|(_, a)| a.id.clone());
    modules.chain(props).collect()
}

/// Whether `id` is on in `tree`: a module (`integrations`) or a full prop id
/// (`integrations.google`). Unknown ids are off.
pub fn effective(tree: &[ModuleState], id: &str) -> bool {
    tree.iter()
        .find_map(|m| {
            if m.module == id {
                return Some(m.enabled);
            }
            m.props.iter().find(|p| p.id == id).map(|p| p.effective)
        })
        .unwrap_or(false)
}

/// [`effective`] on the switches stored now. A failed read is tried once more
/// (a busy pool times out now and then, and a watcher started on that one
/// failure would stay off for the whole app session); a second failure counts
/// as off, so a service that cannot tell stays stopped.
pub async fn is_on(db: &Db, id: &str) -> bool {
    is_on_with(id, || commands::load(db)).await
}

/// [`is_on`] over any loader, so the retry can be tested without a database.
async fn is_on_with<F, Fut>(id: &str, load: F) -> bool
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Vec<ModuleState>, String>>,
{
    try_is_on_with(id, load).await.unwrap_or(false)
}

/// [`is_on`] that returns the second read failure instead of counting it as
/// off, for a caller that can tell the user to try again.
pub async fn try_is_on(db: &Db, id: &str) -> Result<bool, String> {
    try_is_on_with(id, || commands::load(db)).await
}

async fn try_is_on_with<F, Fut>(id: &str, mut load: F) -> Result<bool, String>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<Vec<ModuleState>, String>>,
{
    // A typo or a stale id would read as off for good; `ids_tests` scans the
    // sources, this catches an id built at run time.
    debug_assert!(entry(id).is_some(), "unknown feature id: {id}");
    let mut last = String::new();
    for attempt in 1..=2 {
        match load().await {
            Ok(tree) => return Ok(effective(&tree, id)),
            Err(e) => {
                tracing::warn!(event = "features_load_failed", id = %id, attempt, error = %e);
                last = e;
            }
        }
    }
    Err(last)
}

/// The gate of a command whose feature runs nothing in the background:
/// `Err("feature_disabled: <id>")` while `id` is off, so a stale window cannot
/// reach what the UI hides. A switch the database could not
/// read gives `Err("database_busy: …")`: the feature may well be on, and
/// "turned off" would send the user to Settings for nothing.
pub async fn require(db: &Db, id: &str) -> Result<(), String> {
    gate(id, try_is_on(db, id).await)
}

fn gate(id: &str, read: Result<bool, String>) -> Result<(), String> {
    match read {
        Ok(true) => Ok(()),
        Ok(false) => Err(format!("feature_disabled: {id}")),
        Err(e) => Err(format!("database_busy: {e}")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ModuleState {
    pub module: &'static str,
    pub enabled: bool,
    pub locked: bool,
    /// [`Module::unavailable`].
    pub unavailable: bool,
    pub props: Vec<PropState>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PropState {
    /// Full id, `module.prop`.
    pub id: String,
    /// Saved value; `None` = never saved (the default applies).
    pub stored: Option<bool>,
    pub effective: bool,
    pub locked: bool,
    /// Its module is [`Module::unavailable`].
    pub unavailable: bool,
    pub default: bool,
    /// Full ids of dependencies that are off, while this prop is on.
    pub degraded: Vec<String>,
    /// i18n key explaining a locked, unavailable, module-off or degraded prop.
    pub reason_key: Option<&'static str>,
}

/// Whether a stored switch value reads as on: anything but `false`.
pub(crate) fn value_on(value: &str) -> bool {
    value.trim() != "false"
}

fn stored(rows: &HashMap<String, String>, key: &str) -> Option<bool> {
    rows.get(key).map(|v| value_on(v))
}

/// Effective tree from the `settings` rows (rows the registry does not own are
/// ignored). A module is on when locked or stored/default on; a prop is on
/// when locked, or its module and itself are on. An unavailable module and its
/// props are off, locked or not. Turning a module off never touches its props'
/// stored values, so turning it back on restores them.
pub fn resolve(rows: &HashMap<String, String>) -> Vec<ModuleState> {
    resolve_in(MODULES, rows)
}

fn resolve_in(modules: &[Module], rows: &HashMap<String, String>) -> Vec<ModuleState> {
    let mut tree: Vec<ModuleState> = modules
        .iter()
        .map(|m| {
            let enabled = !m.unavailable && (m.locked || stored(rows, &m.key()).unwrap_or(m.default));
            let props = m
                .props
                .iter()
                .map(|p| {
                    let stored = stored(rows, &p.key(m));
                    let effective = !m.unavailable && (p.locked || (enabled && stored.unwrap_or(p.default)));
                    PropState {
                        id: format!("{}.{}", m.id, p.id),
                        stored,
                        effective,
                        locked: p.locked,
                        unavailable: m.unavailable,
                        default: p.default,
                        degraded: Vec::new(),
                        reason_key: None,
                    }
                })
                .collect();
            ModuleState { module: m.id, enabled, locked: m.locked, unavailable: m.unavailable, props }
        })
        .collect();

    // Second pass: dependencies are checked against effective values.
    let effective: HashMap<String, bool> = tree
        .iter()
        .flat_map(|m| m.props.iter().map(|p| (p.id.clone(), p.effective)))
        .collect();
    for (m, module) in tree.iter_mut().zip(modules) {
        for (p, prop) in m.props.iter_mut().zip(module.props) {
            if p.effective {
                p.degraded = prop
                    .depends_on
                    .iter()
                    .filter(|d| !effective.get(**d).copied().unwrap_or(false))
                    .map(|d| d.to_string())
                    .collect();
            }
            p.reason_key = if p.unavailable {
                Some("features.reason.unavailable")
            } else if p.locked {
                Some("features.reason.locked")
            } else if !m.enabled {
                Some("features.reason.module_off")
            } else if !p.degraded.is_empty() {
                Some("features.reason.missing_dependency")
            } else {
                None
            };
        }
    }
    tree
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn rows(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn prop<'a>(tree: &'a [ModuleState], id: &str) -> &'a PropState {
        tree.iter().flat_map(|m| &m.props).find(|p| p.id == id).unwrap()
    }

    fn module<'a>(tree: &'a [ModuleState], id: &str) -> &'a ModuleState {
        tree.iter().find(|m| m.module == id).unwrap()
    }

    #[test]
    fn fresh_install_defaults_follow_the_table() {
        let tree = resolve(&HashMap::new());
        assert!(!module(&tree, "remote").enabled);
        assert!(!prop(&tree, "remote.web_push").effective, "on in a module that is off");
        assert!(prop(&tree, "remote.web_push").default);
        assert!(prop(&tree, "productivity.notes").effective);
        assert!(!prop(&tree, "productivity.calendar").effective);
        assert!(prop(&tree, "library.builtin_mcp_puppeteer").effective);
        assert!(prop(&tree, "library.code_index").effective);
        assert!(prop(&tree, "app.auto_update").effective);
        assert!(prop(&tree, "app.whats_new").effective);
        assert!(prop(&tree, "app.command_palette").effective);
        assert!(prop(&tree, "sessions.steer").effective);
        assert!(prop(&tree, "files.quicklook").effective);
        assert!(prop(&tree, "files.quicklook").default);
        assert!(tree.iter().flat_map(|m| &m.props).all(|p| p.stored.is_none()));
    }

    /// Remote is Beta and off by default; turning its module on is enough, as
    /// Remote Control and Web Push are on inside it.
    #[test]
    fn remote_is_off_by_default_and_its_module_switch_is_enough() {
        let tree = resolve(&HashMap::new());
        let remote = module(&tree, "remote");
        assert!(!remote.enabled && !remote.unavailable && !remote.locked);
        assert!(!effective(&tree, crate::remote::FEATURE));
        let control = prop(&tree, crate::remote::FEATURE);
        assert!(control.default && !control.unavailable);
        assert_eq!(control.reason_key, Some("features.reason.module_off"));

        let tree = resolve(&rows(&[("feature.remote", "true")]));
        assert!(effective(&tree, crate::remote::FEATURE));
        assert!(effective(&tree, crate::remote::PUSH_FEATURE));
        assert_eq!(prop(&tree, crate::remote::FEATURE).reason_key, None);

        let tree = resolve(&rows(&[("feature.remote", "true"), ("feature.remote.remote_control", "false")]));
        assert!(!effective(&tree, crate::remote::FEATURE));
        assert!(effective(&tree, crate::remote::PUSH_FEATURE));
    }

    /// Off is now the reminder lead `off`, so the old switch is gone: an old row is not portable
    /// and resolving it yields no prop, while Notes stays on.
    #[test]
    fn the_note_reminders_switch_is_retired() {
        assert!(entry("productivity.note_reminders").is_none());
        assert!(owner("feature.productivity.note_reminders").is_none());
        let tree = resolve(&rows(&[("feature.productivity.note_reminders", "false")]));
        assert!(tree.iter().flat_map(|m| &m.props).all(|p| p.id != "productivity.note_reminders"));
        assert!(prop(&tree, "productivity.notes").effective);
        let ids: Vec<&str> = module(&tree, "productivity").props.iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, ["productivity.notes", "productivity.calendar", "productivity.secret_vault"]);
    }

    // The three examples of report §4.2.
    #[test]
    fn module_switch_keeps_prop_choices() {
        let mut r = rows(&[
            ("feature.productivity", "true"),
            ("feature.productivity.calendar", "false"),
            ("feature.productivity.notes", "true"),
        ]);
        let tree = resolve(&r);
        assert!(prop(&tree, "productivity.notes").effective);
        assert!(!prop(&tree, "productivity.calendar").effective);

        r.insert("feature.productivity".into(), "false".into());
        let tree = resolve(&r);
        assert!(!module(&tree, "productivity").enabled);
        assert!(!prop(&tree, "productivity.notes").effective);
        assert!(!prop(&tree, "productivity.calendar").effective);
        assert_eq!(prop(&tree, "productivity.notes").stored, Some(true));
        assert_eq!(prop(&tree, "productivity.notes").reason_key, Some("features.reason.module_off"));

        r.insert("feature.productivity".into(), "true".into());
        let tree = resolve(&r);
        assert!(prop(&tree, "productivity.notes").effective);
        assert!(!prop(&tree, "productivity.calendar").effective);
    }

    #[test]
    fn locked_entries_stay_on() {
        let tree = resolve(&rows(&[
            ("feature.sessions", "false"),
            ("feature.sessions.core", "false"),
            ("feature.code_hosting", "false"),
            ("feature.code_hosting.issue_pr_runs", "false"),
        ]));
        assert!(module(&tree, "sessions").enabled);
        let core = prop(&tree, "sessions.core");
        assert!(core.effective && core.locked);
        assert_eq!(core.stored, Some(false));
        assert_eq!(core.reason_key, Some("features.reason.locked"));
        // A core prop inside a module that can be turned off.
        assert!(!module(&tree, "code_hosting").enabled);
        assert!(prop(&tree, "code_hosting.issue_pr_runs").effective);
        assert!(!prop(&tree, "code_hosting.pr_inbox").effective);
    }

    #[test]
    fn missing_dependency_degrades_but_keeps_the_prop_on() {
        // Off props report no degradation.
        assert!(prop(&resolve(&HashMap::new()), "productivity.calendar").degraded.is_empty());

        let tree = resolve(&rows(&[("feature.productivity.calendar", "true")]));
        let calendar = prop(&tree, "productivity.calendar");
        assert!(calendar.effective);
        assert_eq!(calendar.degraded, vec!["integrations.google".to_string()]);
        assert_eq!(calendar.reason_key, Some("features.reason.missing_dependency"));

        let tree = resolve(&rows(&[
            ("feature.productivity.calendar", "true"),
            ("feature.integrations.google", "true"),
        ]));
        assert!(prop(&tree, "productivity.calendar").degraded.is_empty());
        assert_eq!(prop(&tree, "productivity.calendar").reason_key, None);
    }

    #[test]
    fn legacy_key_is_read_instead_of_the_feature_key() {
        let tree = resolve(&rows(&[
            ("feature.library.builtin_mcp_puppeteer", "true"),
            ("mcp_builtin_puppeteer_enabled", "false"),
        ]));
        assert!(!prop(&tree, "library.builtin_mcp_puppeteer").effective);
        assert_eq!(prop(&tree, "library.builtin_mcp_puppeteer").stored, Some(false));
        assert!(owner("feature.library.builtin_mcp_puppeteer").is_none());
        // `mcp_builtin_google_enabled` stays the MCP page's switch, not the prop's.
        assert!(owner("mcp_builtin_google_enabled").is_none());
        let (m, p) = owner("feature.integrations.google").unwrap();
        assert_eq!((m.id, p.unwrap().id), ("integrations", "google"));
    }

    #[test]
    fn the_vault_keeps_its_saved_switch_under_productivity() {
        let saved = rows(&[("feature.security.secret_vault", "true"), ("feature.security", "false")]);
        let tree = resolve(&saved);
        let vault = prop(&tree, "productivity.secret_vault");
        assert!(vault.effective);
        assert_eq!(vault.stored, Some(true));
        let (m, p) = owner("feature.security.secret_vault").unwrap();
        assert_eq!((m.id, p.unwrap().id), ("productivity", "secret_vault"));
        assert!(owner("feature.security").is_none());
        assert!(owner("feature.productivity.secret_vault").is_none());

        let mut r = saved;
        r.insert("feature.productivity".into(), "false".into());
        let tree = resolve(&r);
        assert!(!prop(&tree, "productivity.secret_vault").effective);
        assert_eq!(prop(&tree, "productivity.secret_vault").stored, Some(true));
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let r = rows(&[
            ("feature.nope", "false"),
            ("feature.sessions.nope", "false"),
            ("feature._seeded", "1"),
            ("feature.text_tools.selection", "false"),
            ("theme", "dark"),
        ]);
        assert_eq!(resolve(&r), resolve(&HashMap::new()));
        for k in r.keys() {
            assert!(owner(k).is_none(), "{k}");
        }
    }

    #[test]
    fn dotted_prop_keys_map_back_to_their_entry() {
        let (m, p) = owner("feature.text_tools.selection.translate").unwrap();
        assert_eq!((m.id, p.unwrap().id), ("text_tools", "selection.translate"));
        let (m, p) = owner("feature.text_tools").unwrap();
        assert_eq!(m.id, "text_tools");
        assert!(p.is_none());
        let (m, p) = owner("mcp_builtin_puppeteer_enabled").unwrap();
        assert_eq!((m.id, p.unwrap().id), ("library", "builtin_mcp_puppeteer"));

        let tree = resolve(&rows(&[("feature.text_tools.selection.translate", "false")]));
        assert!(!prop(&tree, "text_tools.selection.translate").effective);
        assert!(prop(&tree, "text_tools.selection.save_note").default);
    }

    #[test]
    fn text_tools_props_are_on_by_default_and_follow_their_module() {
        let ids = ["text_tools.find_in_page", "text_tools.selection.quote", "text_tools.selection.copy_md"];
        let tree = resolve(&HashMap::new());
        for id in ids {
            let p = prop(&tree, id);
            assert!(p.default && p.effective && !p.locked, "{id}");
        }
        let (m, p) = owner("feature.text_tools.selection.copy_md").unwrap();
        assert_eq!((m.id, p.unwrap().id), ("text_tools", "selection.copy_md"));

        let tree = resolve(&rows(&[("feature.text_tools", "false")]));
        for id in ids {
            assert_eq!(prop(&tree, id).reason_key, Some("features.reason.module_off"), "{id}");
        }
    }

    #[test]
    fn registry_is_consistent() {
        let mut keys = HashSet::new();
        let mut ids = HashSet::new();
        for m in MODULES {
            assert!(keys.insert(m.key()), "duplicate key {}", m.key());
            for p in m.props {
                assert!(keys.insert(p.key(m)), "duplicate key {}", p.key(m));
                assert!(ids.insert(format!("{}.{}", m.id, p.id)));
                assert!(!p.locked || p.default, "locked prop {} must default on", p.id);
            }
            assert!(!m.locked || m.default, "locked module {} must default on", m.id);
            assert!(!(m.locked && m.unavailable), "module {} cannot be both always on and locked off", m.id);
        }
        for m in MODULES {
            for p in m.props {
                for d in p.depends_on {
                    assert!(ids.contains(*d), "{}.{} depends on unknown {d}", m.id, p.id);
                }
            }
        }
        // Every key round-trips through `owner`.
        for k in &keys {
            assert!(owner(k).is_some(), "{k}");
        }
    }

    #[test]
    fn entry_finds_modules_and_dotted_props() {
        let (m, p) = entry("productivity").unwrap();
        assert_eq!(m.id, "productivity");
        assert!(p.is_none());
        let (m, p) = entry("text_tools.selection.translate").unwrap();
        assert_eq!((m.id, p.unwrap().id), ("text_tools", "selection.translate"));
        for id in ["", "nope", "text_tools.selection", "productivity.", "remote_control", "sessions.nope"] {
            assert!(entry(id).is_none(), "{id}");
        }
    }

    #[test]
    fn default_rows_resolve_to_a_fresh_install() {
        let defaults = default_rows();
        let (reset, fresh) = (resolve(&defaults), resolve(&HashMap::new()));
        // Same switches; only `stored` differs.
        assert!(turned_off(&reset, &fresh).is_empty() && turned_off(&fresh, &reset).is_empty());
        assert_eq!(defaults.get("mcp_builtin_puppeteer_enabled").map(String::as_str), Some("true"));
        assert_eq!(defaults.get("feature.text_tools").map(String::as_str), Some("true"));
        // Remote (Beta): a reset turns the module off, with its props back on inside it.
        for (key, want) in [("feature.remote", "false"), ("feature.remote.remote_control", "true"), ("feature.remote.web_push", "true")] {
            assert_eq!(defaults.get(key).map(String::as_str), Some(want), "{key}");
        }
        assert!(!defaults.contains_key("feature.sessions"), "locked module");
        assert!(!defaults.contains_key("feature.code_hosting.issue_pr_runs"), "locked prop");
        assert!(defaults.keys().all(|k| owner(k).is_some()));
    }

    #[test]
    fn effective_reads_modules_and_props() {
        let tree = resolve(&rows(&[("feature.integrations", "false"), ("feature.integrations.google", "true")]));
        assert!(!effective(&tree, "integrations"));
        assert!(!effective(&tree, "integrations.google"), "on, but its module is off");
        assert!(effective(&tree, "productivity"));
        assert!(effective(&tree, "text_tools.selection.translate"));
        assert!(!effective(&tree, "productivity.calendar"));
        for id in ["nope", "mcp_builtin_puppeteer_enabled", "text_tools.selection"] {
            assert!(!effective(&tree, id), "{id}");
        }
    }

    // Rows left by the removed Remote Desktop / File Transfer switches are
    // read as nothing: no prop of that name, and the rest of the module resolves.
    #[test]
    fn stored_rows_of_removed_remote_props_resolve_to_nothing() {
        let tree = resolve(&rows(&[
            ("feature.remote", "true"),
            ("feature.remote.remote_desktop", "true"),
            ("feature.remote.file_transfer", "true"),
        ]));
        let remote = module(&tree, "remote");
        for name in ["remote_desktop", "file_transfer"] {
            assert!(remote.props.iter().all(|p| !p.id.ends_with(name)), "{name}");
            assert!(!effective(&tree, &format!("remote.{name}")), "{name}");
        }
        assert!(remote.props.iter().any(|p| p.id == "remote.web_push"));
        // The props that are left resolve as usual, on with their module.
        assert!(prop(&tree, "remote.web_push").effective);
        assert!(prop(&tree, "remote.remote_control").effective);
        // No owner in the registry, so a settings backup never carries them.
        for key in ["feature.remote.remote_desktop", "feature.remote.file_transfer", "feature._remote_desktop_off"] {
            assert!(owner(key).is_none(), "{key}");
            assert!(!crate::commands::settings::is_portable_setting(key), "{key}");
        }
        assert!(crate::commands::settings::is_portable_setting("feature.remote.web_push"));
    }

    #[test]
    fn turned_off_lists_modules_and_props_that_go_off() {
        let before = resolve(&rows(&[("feature.productivity.calendar", "true")]));
        let after = resolve(&rows(&[("feature.productivity", "false")]));
        assert_eq!(
            turned_off(&before, &after),
            ["productivity", "productivity.notes", "productivity.calendar"]
        );
        assert!(turned_off(&after, &before).is_empty());
    }

    async fn db_with(pairs: &[(&str, &str)]) -> Db {
        let db = sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        sqlx::migrate!("./migrations").run(&db).await.unwrap();
        for (key, value) in pairs {
            crate::commands::settings::set_setting(&db, key, value).await.unwrap();
        }
        db
    }

    #[tokio::test]
    async fn require_refuses_what_is_off() {
        let off = |id: &str| Err(format!("feature_disabled: {id}"));
        let cases: &[(&[(&str, &str)], &str, Result<(), String>)] = &[
            (&[], "productivity.notes", Ok(())),
            (&[], "productivity.calendar", off("productivity.calendar")),
            (&[("feature.productivity.calendar", "true")], "productivity.calendar", Ok(())),
            (&[("feature.productivity", "false")], "productivity.notes", off("productivity.notes")),
            (&[("feature.usage", "false")], "usage", off("usage")),
            (&[("feature.sessions.core", "false")], "sessions.core", Ok(())),
        ];
        for (rows, id, want) in cases {
            assert_eq!(&require(&db_with(rows).await, id).await, want, "{id} with {rows:?}");
        }
        // No settings table: the gate says the database failed, not that the
        // feature is off; a background service still counts it as off.
        let broken = sqlx::sqlite::SqlitePoolOptions::new().connect("sqlite::memory:").await.unwrap();
        let busy = require(&broken, "productivity.notes").await.unwrap_err();
        assert!(busy.starts_with("database_busy: "), "{busy}");
        assert!(!is_on(&broken, "productivity.notes").await);
    }

    /// One case per group of gated commands: the id each one checks is a
    /// real prop, on when its switch is on and refused when it is off.
    #[tokio::test]
    async fn gated_commands_follow_their_prop() {
        use crate::commands::{github, groups, instruction_checks, notes, runs, secret_vault};
        for id in [
            runs::FIND_IN_PAGE_FEATURE,
            crate::commands::session_search::FEATURE,
            crate::commands::library_items::LibraryKind::Agent.feature(),
            crate::commands::library_items::LibraryKind::Command.feature(),
            crate::conductor::worktree::FEATURE,
            crate::import::FEATURE,
            github::PR_INBOX_FEATURE,
            crate::github_mentions::MENTIONS_FEATURE,
            notes::FEATURE,
            secret_vault::FEATURE,
            instruction_checks::FEATURE,
            groups::FEATURE,
            crate::commands::google::FEATURE,
            crate::commands::gcalendar::FEATURE,
            crate::commands::stats::STATS_FEATURE,
            crate::commands::aws_accounts::FEATURE,
            crate::commands::azure_accounts::FEATURE,
            crate::commands::vps_servers::FEATURE,
            crate::commands::translate::SELECTION_FEATURE,
            crate::remote::PUSH_FEATURE,
            crate::schedules::FEATURE,
            crate::commands::updates::FEATURE,
            crate::commands::files::quicklook::FEATURE,
        ] {
            let (m, p) = entry(id).unwrap_or_else(|| panic!("{id} is not in the registry"));
            let key = p.unwrap().key(m);
            let on = db_with(&[(m.key().as_str(), "true"), (key.as_str(), "true")]).await;
            // A module locked off (`Module::unavailable`) refuses even with every switch stored on.
            let want = if m.unavailable { Err(format!("feature_disabled: {id}")) } else { Ok(()) };
            assert_eq!(require(&on, id).await, want, "{id}");
            let off = db_with(&[(key.as_str(), "false")]).await;
            assert_eq!(require(&off, id).await, Err(format!("feature_disabled: {id}")), "{id}");
        }
    }

    /// Calendar calls go to Google: the Calendar alone is not enough.
    #[tokio::test]
    async fn calendar_commands_also_need_google() {
        use crate::commands::gcalendar;
        let calendar = ("feature.productivity.calendar", "true");
        let google = ("feature.integrations.google", "true");
        let cases: &[(&[(&str, &str)], Result<(), String>)] = &[
            (&[calendar, google], Ok(())),
            (&[calendar], Err("feature_disabled: integrations.google".into())),
            (&[google], Err("feature_disabled: productivity.calendar".into())),
        ];
        for (rows, want) in cases {
            assert_eq!(&gcalendar::require(&db_with(rows).await).await, want, "{rows:?}");
        }
    }

    #[tokio::test]
    async fn a_failed_switch_read_is_tried_once_more_before_counting_as_off() {
        let on = resolve(&HashMap::new());
        let id = on.iter().find(|m| m.enabled).map(|m| m.module).unwrap();
        // One timed-out read, then the real answer.
        let mut calls = 0;
        let flaky = is_on_with(id, || {
            calls += 1;
            let res = if calls == 1 { Err("pool timed out".to_string()) } else { Ok(on.clone()) };
            async move { res }
        })
        .await;
        assert!(flaky);
        assert_eq!(calls, 2);
        // Two failures: off.
        let mut calls = 0;
        let broken = is_on_with(id, || {
            calls += 1;
            async { Err::<Vec<ModuleState>, _>("pool timed out".to_string()) }
        })
        .await;
        assert!(!broken);
        assert_eq!(calls, 2);
        // The same two failures, told apart from "off" for a command's gate.
        let mut calls = 0;
        let read = try_is_on_with(id, || {
            calls += 1;
            async { Err::<Vec<ModuleState>, _>("pool timed out".to_string()) }
        })
        .await;
        assert_eq!(read, Err("pool timed out".to_string()));
        assert_eq!(calls, 2);
        assert_eq!(try_is_on_with(id, || async { Ok(on.clone()) }).await, Ok(true));
    }

    #[test]
    fn the_gate_tells_a_busy_database_from_a_switch_that_is_off() {
        assert_eq!(gate("productivity.notes", Ok(true)), Ok(()));
        assert_eq!(gate("productivity.notes", Ok(false)), Err("feature_disabled: productivity.notes".into()));
        assert_eq!(
            gate("productivity.notes", Err("pool timed out".into())),
            Err("database_busy: pool timed out".into())
        );
    }
}
