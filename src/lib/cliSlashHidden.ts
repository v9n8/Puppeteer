// Claude CLI built-ins hidden from the `/` palette (desktop composer and Controller web):
// each one either does nothing visible in Puppeteer or changes CLI state Puppeteer does not
// track (Puppeteer has its own UI for it). A denylist, not an allowlist, so a command a newer
// CLI adds still shows. Probed on CLI 2.1.346 (the sidecar's bundled CLI), cross-checked
// against the init lists of 2.1.319 and 2.1.352. Hidden is not blocked: a hidden command
// typed in full is sent as before. Codex lists come from its sidecar and are never filtered.
export const HIDDEN_CLAUDE_SLASH: ReadonlySet<string> = new Set([
  'color', // sets a terminal session color Puppeteer never shows
  'focus', // answers "isn't available here yet" outside the terminal
  'agents', // wizard removed; prints only a pointer to the docs
  'config', // writes CLI config keys Puppeteer does not read back
  'output-style', // Puppeteer's response-style chip owns the style
  'rename', // names the CLI session; Puppeteer keeps its own title
  'mcp', // prints a count and sends you to the terminal; Puppeteer has MCP screens
  'heapdump', // writes a CLI heap snapshot (debug only)
  'fast', // toggles a billed CLI mode Puppeteer does not show
  'autocompact', // Puppeteer has its own auto-compact setting
  'auto-mode-setup', // writes permission settings; Puppeteer owns the permission mode
  'import', // imports into CLI files Puppeteer does not show
  'usage-credits', // billing flow for the terminal / claude.ai
  'extra-usage', // billing flow for the terminal / claude.ai
  'design-consent', // internal consent toggle, no Puppeteer UI (gone in 2.1.352)
  'design-revoke', // internal consent toggle, no Puppeteer UI (gone in 2.1.352)
  'workflow-launch-exec', // CLI-internal launcher (`workflow-authoring` is a skill and stays)
])
// Names starting with `__` are CLI-internal (today `__remote-workflow`).
const INTERNAL_PREFIX = '__'

/**
 * The names the palette may offer, in their order. Claude only: denylisted names and
 * `__` names are dropped unless a skill / command with that name is on disk
 * (`diskNames`: the `library_scan` names of the engine; the user's own item wins).
 * Any other engine → a copy of the list, item for item.
 */
export function visibleSlashCommands(
  names: readonly string[],
  engine: string,
  diskNames: { has(name: string): boolean },
): string[] {
  if (engine !== 'claude') return [...names]
  return names.filter((name) =>
    diskNames.has(name) || (!HIDDEN_CLAUDE_SLASH.has(name) && !name.startsWith(INTERNAL_PREFIX)))
}
