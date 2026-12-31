# Puppeteer documentation

| Section | What it is for |
|---|---|
| [User guide](#user-guide) | How to use each feature: steps, limits, settings, Claude / Codex and OS differences |
| [Internals](#internals) | Why some parts are built the way they are (not a code tour) |
| [Release](release.md) | How a release is cut |
| [Run guide](run-guide.md) | Running and debugging the app from source (Vietnamese) |
| [Design](design/) | Historical design preview and mockups (the design system lives in [`src/components/ui/DESIGN_SYSTEM.md`](../src/components/ui/DESIGN_SYSTEM.md)) |

For install and first run, see the [project README](../README.md).

## User guide

1. [Sessions](user/sessions.md): Claude and Codex sessions, Queue and Steer, permission modes
2. [Rewind and Fork](user/rewind-and-fork.md)
3. [Board and flags](user/board-and-flags.md)
4. [History, search, archive and Trash](user/history-and-trash.md)
5. [Conductor and workers](user/conductor.md)
6. [PR Reviews (PR Inbox)](user/pr-inbox.md)
7. [Skills, Rules and MCP (Library)](user/agent-library.md)
8. [Notes, reminders and secret notes](user/notes-and-vault.md)
9. [Scheduled prompts](user/schedules.md)
10. [Accounts and quota](user/accounts-and-quota.md): several accounts, auto-balance, continue after a quota reset
11. [Config health](user/config-health.md): settings that point at something that is gone
12. [Settings backup](user/settings-backup.md): move your setup to another machine, automatic backups
13. [Remote control relay (Beta)](user/remote-relay.md): host the relay your phone connects through, with one command

Most features can be turned off in **Settings → Features**; core parts such as Sessions, Skills, Rules and MCP stay on. Config health and Trash are always on, in the sidebar footer. A feature that is off stops completely and keeps its data.
Page names follow the English UI text (`src/i18n/locales/en`).

## Internals

- [Warm sidecar](internals/warm-sidecar.md)
- [Continue after a quota reset](internals/quota-resume.md)
- [Credential broker](internals/credential-broker.md)
- [Quitting while runs are live](internals/quit-stop.md)
