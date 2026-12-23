# Notes, reminders and secret notes

## What it is for
Notes can be plain text or tasks, with **Status** (To do, In progress, Done), **Priority** (1 High, 2 Medium, 3 Low) and a **Deadline**. **Secret notes** are encrypted in a vault that no agent can read.

## How to use
**Notes and reminders**
1. Open **Notes**, create a note and set its fields. Filter by deadline (Overdue, Today, Next 7 days, none, range), sort and group the list.
2. The bell button in the Notes header shows when you are reminded (for example "Remind 15 minutes before"). Click it to choose how long before the deadline you get a system notification, or **Off** for no note reminders at all.

**Secret notes**
1. First use: create the vault with a password or PIN of at least 6 characters, then copy the recovery key. It is shown once.
2. Create a secret note, or turn a regular note into one with **Make secret**.
3. The vault locks after a chosen idle time, on screen lock and on sleep. Unlock with the password or the recovery key.
4. Vault settings: change the password (this makes a new recovery key and invalidates the old ones) and merge notes that came from another vault (another device or a backup).

## Limits
- Lose the password and the recovery key, lose the notes.
- Secret notes are never in the database and are not reachable by AI sessions, MCP tools or Remote Control.
- Deadlines of secret notes notify only that some are waiting; unlock to see which.

## Related settings
**Settings → Features → Productivity**: Notes, Calendar, Secret notes (vault).

## Claude and Codex, and OS
Agents see regular notes through the built-in Puppeteer MCP, for both engines. The vault key is kept in the OS credential store: Keychain (macOS), Credential Manager (Windows), Secret Service (Linux). The UI text says "Keychain" on all three.

Code: `src/views/NotesView.vue`, `src/views/SecretNotesWindow.vue`, `src-tauri/src/secret_vault/`, `src-tauri/src/commands/note_reminders.rs`.
