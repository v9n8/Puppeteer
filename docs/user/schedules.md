# Scheduled prompts

## What it is for
A schedule opens a new session in its project and sends it a prompt at a set time.

## How to use
1. Open **Schedules**, then **New schedule**. Pick the project, write the prompt and choose a **permission mode**.
2. Timing: **Every N minutes**, **Every day**, **Some weekdays**, or **Once**.
3. A new schedule starts switched off: switch it on in the list (**Run this schedule**).
4. **Run once now** starts it immediately and keeps the next run unchanged. **Open session** shows the last session it started.
5. An agent can *propose* a schedule from a session. A proposed one must be opened, reviewed and saved before it can be switched on.

## Limits
- Schedules run only while Puppeteer is open. A slot missed while it was closed runs once when it opens again.
- If the previous session of a schedule is still running, the next run is skipped.
- Nobody is watching a scheduled run: in **Manual** a tool that needs approval waits and the next runs are skipped; in **Auto** such a call is declined so the next runs go on; Accept edits and Bypass permissions act without asking. Plan only reads and thinks.
- Deleting a schedule keeps the sessions it already opened.

## Related settings
**Settings → Features → Agent orchestration → Scheduled prompts**. It is opt-in: off on a fresh install, because it starts agent runs while nobody is at the machine. Turn it on there first.

## Claude and Codex, and OS
Same for both engines. Needs the app open on all three OS; there is no background service.

Code: `src/views/SchedulesView.vue`, `src-tauri/src/schedules/` (`runner.rs`).
