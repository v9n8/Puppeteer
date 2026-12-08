// The composer's `/` palette rules, shared by the desktop composer and the
// Controller web composer: which commands match a query, when a `/` before the
// caret opens the palette, and what a pick writes. lib/slashCommand stays about
// sending a command.

// A query may start right after one of these in a name, so `/docx` finds
// `anthropic-skills:docx` and `/ba` finds `g-ba`.
const SEGMENT_SEPARATORS = '-_:'
// Names the engine advertises: letters, digits, `-`, `_` and the plugin `:`.
const SLASH_TOKEN = /^[A-Za-z0-9_:-]*$/

/** 4 prefix · 3 a segment after a separator starts with it · 2 contains · 0 no match. */
function slashScore(name: string, q: string): number {
  const n = name.toLowerCase()
  if (n.startsWith(q)) return 4
  for (let i = 1; i < n.length; i++) {
    if (SEGMENT_SEPARATORS.includes(n[i - 1]) && n.startsWith(q, i)) return 3
  }
  return n.includes(q) ? 2 : 0
}

/**
 * Commands matching `query`, best first, case-insensitive. Equal ranks keep the
 * engine's order (Array#sort is stable). An empty query returns every command:
 * no cap, since a long list scrolls and a cut would hide the plugin items at its end.
 */
export function matchSlashCommands(commands: readonly string[], query: string): string[] {
  const q = query.toLowerCase()
  if (!q) return [...commands]
  return commands
    .map((c) => ({ c, s: slashScore(c, q) }))
    .filter((x) => x.s > 0)
    .sort((a, b) => b.s - a.s)
    .map((x) => x.c)
}

/**
 * The palette query when `/` is the composer's first character and the text from
 * it to the caret is one token; else null. Only position 0 counts because the
 * CLI runs a command only at the start of the prompt. Text after the caret is
 * allowed, so a command can be typed in front of an existing prompt.
 */
export function slashQueryAt(text: string, caret: number): string | null {
  if (caret < 1 || text[0] !== '/') return null
  const token = text.slice(1, caret)
  return SLASH_TOKEN.test(token) ? token : null
}

/**
 * Text and caret after picking `cmd`: `[0, caret)` becomes `/cmd`, the rest is
 * kept, with one space between them unless the rest already starts with whitespace.
 */
export function insertSlashCommand(text: string, caret: number, cmd: string): { text: string; caret: number } {
  const head = `/${cmd}`
  const rest = text.slice(caret)
  if (!rest) return { text: head, caret: head.length }
  if (/^\s/.test(rest)) return { text: head + rest, caret: head.length }
  return { text: `${head} ${rest}`, caret: head.length + 1 }
}

/**
 * `insertSlashCommand` guarded against a stale list: only the input, click and
 * IME events re-run detection, so ←, Home or End can move the caret while the
 * palette still shows the list for `query`. A pick then would leave junk such
 * as `/g-ba /g-b`. Null when the caret no longer sits at the end of that query;
 * the caller closes the palette and inserts nothing.
 */
export function pickSlashCommand(
  text: string, caret: number, query: string, cmd: string,
): { text: string; caret: number } | null {
  return slashQueryAt(text, caret) === query ? insertSlashCommand(text, caret, cmd) : null
}
