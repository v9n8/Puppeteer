# Accounts and quota

## What it is for
Use several Claude (Pro / Max) and Codex (ChatGPT) subscriptions, spread usage across them, and carry on a session after its plan quota resets.

## Video

Several accounts (Vietnamese captions):

https://github.com/user-attachments/assets/e019ced1-9326-40af-9796-20bc486c9342

## How to use
**Accounts**
1. **Settings → Engines & accounts → Add account**: Claude creates a profile and opens the browser to sign in; Codex creates its own `CODEX_HOME` and runs `codex login`. The first account is the default.
2. Link an account to a project to pin it. Running and resumed sessions keep the account they started with.
3. **Auto-balance** points the default at the least-used ready account (Claude: minimum minutes between swaps and a swap threshold; Codex: one switch). It only changes the default; no session is moved.

**Sign-in check**
1. Before the first run of an engine, the composer asks that engine's CLI whether the login the run will use (the chosen account, or the CLI's global login) is signed in. It uses the CLI's status command only, so it costs no quota.
2. If it is not signed in, a warning banner shows above the composer with an **Open Accounts** button (Settings → Engines & accounts) and a close button. **Send** still works.
3. The answer is remembered until you close the app or sign in again in Settings, per engine and login. Closing the banner hides it for that login until the app restarts.

**Quota**
1. The usage view follows each engine's plan windows: a rolling 5-hour window and a weekly window. **Settings → Limits** sets a warning percent (a toast; it never blocks) and the budget guardrail.
2. When the plan quota stops a session and the reset time is known, the quota notice offers **Continue at HH:MM**. Click it and the session sends `Continue where you left off.` a minute after the reset.
3. **Continue automatically when the quota resets** (Settings → Limits) does that by itself. It is off by default.
4. A pending continue shows "Will continue at …" with **Cancel**. Sending any message yourself cancels it.
5. Sending a message while over the budget, with the reset time known, the dialog offers **Send at HH:MM** next to **Send now** and **Cancel**. **Send at** keeps that exact message (text, quotes, images, files) as a queued chip "Sends at HH:MM" and sends it a minute after the reset; **Unschedule** on the chip keeps it without a time. A queued message the budget holds gets the same time by itself. A scheduled message replaces the fixed continue of the session.

## Limits
- No known reset time means no offer: the app never guesses one.
- The continue is skipped, with a notification, when the usage block threshold is still reached, the session cannot be resumed, or the mode it ran in is not known.
- It resumes in the mode the session last ran in, not the defaults.
- A scheduled message goes out only from the main window, once, and the budget is checked again then: still over, it moves to a later reset once, then stays queued and you are told. More than 24 hours late (the app was closed), it is not sent.
- Without plan data (for example API-key sessions) the quota settings do nothing.
- The sign-in check shows nothing when it cannot get an answer (no CLI, a timeout, an account without a login folder).

## Related settings
Settings → Engines & accounts, Limits, Routing. Your global `~/.claude` and `~/.codex` logins are not touched by adding or removing accounts. Puppeteer never stores passwords or tokens itself: each CLI keeps its own sign-in token in the account's profile folder under the app data folder (`claude-accounts/<id>`, `codex-accounts/<id>`), so treat that folder as private.

## Claude and Codex, and OS
Both engines have accounts, auto-balance and quota continue; the reset time comes from different signals per engine, see [Continue after a quota reset](../internals/quota-resume.md). Sign-in opens the default browser on all three OS.

Code: `src-tauri/src/commands/claude_accounts.rs`, `codex_accounts.rs`, `account_balance.rs`, `src-tauri/src/runs/limit_resume.rs`, `src-tauri/src/commands/sign_in_check.rs`, `src/components/sessions/RunSignInNotice.vue`.
