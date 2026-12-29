// Shared by the sidecar tests: import it first, before any other import.
// A shell inside a Puppeteer session carries the session's env (resume id, effort, run-user-hooks,
// the broker's git config…). Spawned sidecars inherit it and some modules read it at load
// (user-hooks.mjs, model-list.mjs, mcp-probe.mjs), so a test run there would not match CI: start clean.
for (const k of Object.keys(process.env)) if (/^PUPPETEER_|^CLAUDE_CODE_DISABLE_BACKGROUND_TASKS$|^GIT_CONFIG_(COUNT|PARAMETERS|KEY_\d+|VALUE_\d+)$/.test(k)) delete process.env[k]
