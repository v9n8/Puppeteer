//! The `puppeteer` MCP server's tool groups and the gates a run gets from the
//! feature switches (moved out of `mcp.rs`, which is over the file-size cap).

/// Tool groups of the `puppeteer` server, each behind one feature. The names
/// are what `sidecar-mcp/lib/feature-groups.mjs` reads from
/// `PUPPETEER_MCP_DISABLED_GROUPS`; `sidecar-mcp/lib/feature-live.mjs` mirrors
/// this table (`test-feature-live.mjs` checks it).
const PUPPETEER_TOOL_GROUPS: &[(&str, &str)] = &[
    ("notes", "productivity.notes"),
    ("slack", "integrations.slack"),
    // `slack_threads_*` serve all three sources: hidden once all three are off;
    // rows of an off source are left out (`sidecar-mcp/lib/slack-store.mjs`).
    ("discord_threads", "integrations.discord"),
    ("telegram_threads", "integrations.telegram"),
    ("vps", "infra_access.vps"),
    // `cloud_accounts_list` serves both: hidden once both are off, and it
    // leaves out the accounts of the one that is off.
    ("aws", "infra_access.aws"),
    ("azure", "infra_access.azure"),
    // `schedule_propose`: an agent proposes, the Schedules screen decides.
    ("schedules", "orchestration.schedules"),
    ("dev_servers", "orchestration.dev_servers"),
    // `code_index`: read-only, so plan mode keeps it.
    ("code_index", "library.code_index"),
    ("session_history", "sessions.cross_session_search"),
    // `pr_inbox_list` / `pr_review_history` / `mentions_list`: read-only, so plan mode keeps them.
    ("github_inbox", "code_hosting.pr_inbox"),
];

/// Groups a run in plan mode never gets, whatever the switches say: plan mode
/// is read-only, and `dev_server_*` start and stop processes.
const PLAN_MODE_HIDDEN_GROUPS: &[&str] = &["dev_servers"];

/// What the feature switches and the run's permission mode let a run launched
/// now get. Read once per start or resume: a run keeps the servers it was
/// launched with, even when it leaves plan mode midway.
#[derive(Debug, PartialEq, Eq)]
pub struct BuiltinGates {
    pub puppeteer: bool,
    /// The MCP page switch (`mcp_builtin_google_enabled`) must be on too.
    pub google: bool,
    /// `puppeteer` tool groups to hide.
    pub disabled_groups: Vec<&'static str>,
}

pub fn builtin_gates(tree: &[crate::features::ModuleState], permission_mode: &str) -> BuiltinGates {
    use crate::features::effective;
    BuiltinGates {
        puppeteer: effective(tree, "library.builtin_mcp_puppeteer"),
        google: effective(tree, "integrations.google"),
        disabled_groups: PUPPETEER_TOOL_GROUPS
            .iter()
            .filter(|(group, id)| {
                !effective(tree, id) || (permission_mode == "plan" && PLAN_MODE_HIDDEN_GROUPS.contains(group))
            })
            .map(|(group, _)| *group)
            .collect(),
    }
}
