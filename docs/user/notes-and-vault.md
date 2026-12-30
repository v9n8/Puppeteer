# Notes, reminders and secret notes

## What it is for
Notes can be plain text or tasks, with **Status** (To do, In progress, Done), **Priority** (1 High, 2 Medium, 3 Low) and a **Deadline**. **Secret notes** are encrypted in a vault that no agent can read.

## Video

Notes with deadlines (Vietnamese captions):

https://github.com/user-attachments/assets/db96b975-1116-415e-af59-84c6e3d9912a

## How to use
**Notes and reminders**
1. Open **Notes**, create a note and set its fields. Filter by deadline (Overdue, Today, Next 7 days, none, range), sort and group the list.
2. The bell button in the Notes header shows when you are reminded (for example "Remind 15 minutes before"). Click it to choose how long before the deadline you get a system notification, or **Off** for no note reminders at all.

**Secret notes**
1. First use: create the vault with a password or PIN of at least 6 characters, then copy the recovery key. It is shown once.
2. Create a secret note, or turn a regular note into one with **Make secret**.
3. The vault locks after a chosen idle time, on screen lock and on sleep. Unlock with the password or the recovery key.
4. Vault settings: change the password (this makes a new recovery key and invalidates the old ones) and merge notes that came from another vault (another device or a backup).
5. To be reminded of a secret note's deadline even while the vault is locked, turn on **Public deadline reminder** under its **Deadline**. The switch shows once the note has a deadline and is off by default.

## Limits
- Lose the password and the recovery key, lose the notes.
- Titles and contents of secret notes are never in the database and are not reachable by AI sessions, MCP tools or Remote Control.
- By default a secret note's deadline is reminded once the vault was unlocked since the app started; while it stays locked, one notice says that some are waiting.
- With **Public deadline reminder** on, that note is reminded on time even while the vault is locked or right after a restart. The notification shows only the deadline, never the title. Its deadline (with an opaque id) is kept outside the encryption, on this device only: not in backups, not synced, rebuilt when you unlock the vault on another device.

## Related settings
**Settings → Features → Productivity**: Notes, Calendar, Secret notes (vault).

## Claude and Codex, and OS
Agents see regular notes through the built-in Puppeteer MCP, for both engines. The vault key is kept in the OS credential store: Keychain (macOS), Credential Manager (Windows), Secret Service (Linux). The UI text says "Keychain" on all three.

Code: `src/views/NotesView.vue`, `src/views/SecretNotesWindow.vue`, `src-tauri/src/secret_vault/`, `src-tauri/src/commands/note_reminders.rs`.
