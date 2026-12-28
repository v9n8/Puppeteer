# Config health

## What it is for
Finds settings that point at something that is gone (a deleted account, a missing folder, a Model that is no longer offered), so you fix them before a session fails.

## How to use
1. Open **Config health** in the sidebar. The badge on its icon counts errors and warnings (not info).
2. Each issue shows what is wrong and what it breaks. App-wide issues come first, then one block per Project (click the Project name to open its settings).
3. Narrow the list with the **Severity** filter: **All**, **Errors**, **Warnings**, **Info**.
4. Per issue, use the buttons it offers: a fix (for example **Clear the account pin**), **Open setting** to jump to the place, or **Dismiss** (warnings and info only) to hide it until it changes.
5. **Rescan** checks again now. Puppeteer also checks on start, every 30 minutes and after changes.
6. When a scan finds new errors, a **Configuration problems found** popup offers **Open Config health** or **Later**.
7. A Project's health card opens this page filtered to that Project; clear the filter with the × next to "Filtering".

## Limits
- It checks settings only; it does not start a session to prove one works.
- Errors cannot be dismissed, only fixed.

## Related settings
The issue's **Open setting** button leads to the exact screen (Settings, Project settings, Schedules, MCP servers).

## Claude and Codex, and OS
Both engines are checked (account pins, Models, Effort, Engine overrides). No OS difference.

Code: `src/views/ConfigHealthView.vue`, `src/stores/configHealth.ts`, `src-tauri/src/config_health/`.
