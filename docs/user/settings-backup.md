# Settings backup

## What it is for
Carry your whole Puppeteer setup to another machine in one file, and keep automatic copies of it.

## How to use
Open **Settings → Devices**. The backup is the **File backup** card (export and import) and the **Automatic backup** card. The backup writes a local file and does not need Remote Control, so it works while Remote Control is turned off.

**Export**
1. Press **Export** and pick where to save the `*.puppeteer-backup` file.
2. The file holds app settings, the Skills / Rules library with groups, Agents and Commands, MCP servers, VPS servers, account details (GitHub, GitLab, AWS, Azure, Google, Claude, Codex), notes, Slack threads and projects with what is enabled for them. Session history stays on the machine.
3. Secrets (tokens, MCP values, SSH passphrases) go in only if you tick **Include secrets (encrypted)** and set a password of at least 8 characters. Puppeteer cannot recover that password. Without it the file has no secrets and the accounts must sign in again after import.

**Import**
1. Press **Choose backup file**. Enter the password to restore the secrets, or leave it empty to import without them.
2. **Items to import** lists every entry as **New**, **Will overwrite**, **Identical** or **Keeps this computer's newer copy**. Untick what you do not want.
3. An MCP server or worktree script in the list shows the command it launches, with its env names (never values); query values in a server URL are hidden. Ticked ones can run commands on this computer: untick any you do not trust.
4. Press **Import**. The **Import result** shows what was **New**, **Updated** or **Same** per section, including sections such as Response styles, Archived Sessions and Channel bots, and the accounts to sign in again.

**Automatic backup**
1. Turn on **Back up automatically** and **Choose…** a folder (for example one that iCloud Drive, OneDrive or Dropbox syncs).
2. Set **How often** (**Daily** or **Weekly**) and **Backups to keep**. Older ones are deleted.
3. **Set password** if the automatic backups should include secrets, encrypted. The password is kept in this computer's secret store. **Back up now** writes one at once.
4. Use one folder per computer: each one keeps only its newest backups and would delete the other's.

## Limits
- Import merges by name: an item with the same name is overwritten, a new one is added, nothing on this machine is deleted. Replaced Skill and Rule files are moved to the legacy backups.
- A new MCP server from a backup is saved turned off, whatever the file says. Turn it on in MCP settings after you check it. A server whose command changed, or that gains an env name (such as `NODE_OPTIONS`), is turned off too.
- Claude, Codex and Azure logins never travel in the file: sign in again. Validate AWS profiles on this machine.
- Before an import changes anything, Puppeteer saves your current settings (without secrets) in the `settings-backups` folder of the app data folder. It keeps the newest ones, as many as **Backups to keep**, apart from the automatic backups, so one never deletes the other. If this copy cannot be written, nothing is imported. The import result shows the path.
- The file holds your notes: keep it private.

## Related settings
**Settings → Devices**. The automatic folder and its password stay on this machine and are not part of a backup.

## Claude and Codex, and OS
Claude and Codex accounts travel as details only; the sign-in does not. The backup file is the same on every OS; project paths under the old home folder are moved under this machine's home.

Code: `src/components/SettingsBackup.vue`, `src/components/settings/AutoBackupSettings.vue`, `src-tauri/src/commands/settings_backup.rs`, `settings_backup/auto.rs`.
