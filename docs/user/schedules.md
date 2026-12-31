# Scheduled prompts

## What it is for
A schedule opens a new session in its project and sends it a prompt at set times, also while you are away.

## How to use
**Create and edit**
1. Open **Schedules**, then **New schedule**. The editor opens beside the list: **What** (name, project, prompt), **When it runs**, **Runs with**, and **What may the agent do when nobody is watching?**
2. **When it runs**:
   - **Every N minutes or hours**, with an optional **From** time (intervals up to 24 hours) so runs land on fixed times: every 4 hours from 08:00 runs at 08:00, 12:00, 16:00…
   - **Pick days of the week**, at one or more times (**Add time**, up to 12). All seven days is saved as "Every day".
   - **Once**, at a date and time in the future.

   Below it, **Next: …, then …** shows the next two runs.
3. **Runs with**: **Engine** (Claude or Codex), then **Account**, **Model** and **Effort**. Each of the last three can stay on **Follow Project (…)**, which uses what the project uses at run time. Switching the engine puts account and model back on Follow Project.
4. **Save & enable** saves the schedule and switches it on; **Save only** saves it switched off. If it saved but could not switch on, it says why and keeps the schedule. When you edit, **Save changes** works once something changed.
5. **Test run now** (also on each row) starts a run at once; the next scheduled run stays as it was.

**The list**
1. Schedules are grouped into **Needs your attention**, **On** and **Off**. The **Project** select filters them.
2. **Needs your attention** holds an agent's proposal, a schedule paused after 3 failures, and an enabled one whose last start failed, whose pinned choices need a look, or that is **Blocked by the previous Session** (**Open session** opens that session).
3. A chip names a pinned choice that needs a look: the engine cannot run, the account was removed or is signed out, or the model is no longer usable. **Update** opens the editor at **Runs with**, where the field says what the next run will do. Config health lists the same problems.

**Proposals from an agent**
An agent in a session can propose a schedule. It arrives switched off, in **Read and plan only** mode, as a card in **Needs your attention** with the session it came from, its timing and its first run. **Switch this on** enables it as it is; **Review & edit** opens it in the editor to change it first, then **Save only** or **Save & enable**; **Discard proposal** moves it to the Trash (with Undo). It never runs before one of these.

**Run history**
1. The **Run history** tab lists every run: on time, catch-up and test runs, and the times a schedule was skipped, missed or could not start, with the reason. **Run history (n)** in the editor opens it filtered to that schedule; **View errors** on a paused row shows its failed runs.
2. Filter with the search box, **Schedule**, **Result**, **How it ran**, **Engine** and **Dates**, or the result cards on top. A run more than a minute late shows "(late 1 h 42)". **Open Session** opens the session a run started.
3. Each schedule keeps only its last 100 runs.

## Limits
- Schedules run only while Puppeteer is open and the computer is awake. A time missed meanwhile follows **If a time is missed (app closed, computer asleep)**: **Run it if at most 2 hours late** (the default; later it is recorded as Missed), **Always run it once**, or **Skip it, wait for the next one**. Several missed times run once at most.
- If the last session of a schedule is still running, the next run is skipped. After 2 skips in a row one desktop notice ("… did not run twice") opens the session that blocks it.
- After 3 failed starts in a row a schedule switches itself off (**Paused after 3 failures in a row**). Switching it on again resets the count. A start error with no known cause reads "The session could not start. The error was written to the log."
- Nobody is watching a scheduled run. **Ask before each action**: a tool that needs approval waits, and later runs are skipped meanwhile. **Decide alone, decline what is unsure**: such a call is declined, so later runs go on. **Edit files without asking** and **Do everything without asking** act without asking (the last one needs **Allow everything** first). **Read and plan only** only reads and thinks.
- Each run obeys the unattended limits of **Settings → Limits** (minutes and model calls), shown in the editor. A run that reaches one stops with **Stopped: time limit reached** or **Stopped: model call limit reached**.
- Deleting moves a schedule to the Trash (it asks first when the schedule is on) and keeps the sessions it opened. Times that came due while it was in the Trash, or while Schedules were switched off, show as Missed in its history.

## Related settings
- **Settings → Features → Agent orchestration → Scheduled prompts**. It is opt-in: off on a fresh install, because it starts agent runs while nobody is at the machine.
- **Settings → Features → App → Keep the computer awake for schedules**: off by default. It holds idle sleep from 10 minutes before a run until its session starts. It does not wake a computer that is already asleep, and closing the lid still sleeps it.
- **Settings → Limits**: the unattended limits, and **Notifications → Schedule could not run** for the failure, pause and skip notices.

## Claude and Codex, and OS
Same for both engines: each schedule pins one, and its account, model and effort are checked against that engine. Needs the app open on all three OS; there is no background service. Keep-awake works on macOS, Linux and Windows.

Code: `src/views/SchedulesView.vue`, `src/components/schedules/`, `src/lib/schedules.ts`, `src-tauri/src/schedules/` (`runner.rs`, `catch_up.rs`, `firings.rs`), `src-tauri/src/runs/keep_awake/slots.rs`.
