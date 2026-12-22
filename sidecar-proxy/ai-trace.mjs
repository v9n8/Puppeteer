// AI-trace detector, shared by the per-run git hooks (`puppeteer-git-hook.mjs`:
// commit messages, pushed commits) and the gh / glab shim (`shim-ai-trace.mjs`:
// PR, MR, issue and comment text the broker then denies).
//
// A trace is a SIGNATURE an AI tool leaves on its work: a `Co-Authored-By:
// Claude` trailer, a "Generated with Claude Code" footer, an AI noreply address
// as an identity, a bare claude.ai/code link. A plain mention of a tool is not
// one: "Fix the Claude sidecar" passes. Matching is per line; a trailing `\r`
// (a message written on Windows) is ignored for matching and kept in output.

// Names that only ever mean an AI tool, matched as whole words. Ambiguous human
// first names (Devin, Jules, Cody) are left out so `Co-authored-by: Devin Smith`
// passes; those tools are still caught by their address or footer. Known
// limit, accepted: a human co-author whose first name is one of these
// (`Co-authored-by: Claude Monet`, `Gemini Rivera`) is reported as a trace.
const AI_NAMES =
  'claude(?:\\s+code)?|anthropic|codex|openai|chatgpt|gpt-?\\d[\\w.-]*|(?:github\\s+)?copilot|gemini|cursor|aider|devin-ai-integration|windsurf|codeium|tabnine'
const AI_EMAILS =
  'noreply@anthropic\\.com|[\\w.+-]*@openai\\.com|[\\w.+-]*copilot@users\\.noreply\\.github\\.com|cursoragent@cursor\\.com|noreply@aider\\.chat|[\\w.+-]*devin-ai-integration\\[bot\\]@users\\.noreply\\.github\\.com'

// Names that cannot be a common word, for the 🤖 rule (`cursor`, `copilot`,
// `gemini` can: "🤖 Fix cursor position bug" is an ordinary subject).
const STRONG_AI_NAMES = 'claude|anthropic|codex|openai|chatgpt|gpt-?\\d[\\w.-]*'
// Decoration around a footer's words: anything but a letter or digit, or a
// simple HTML tag (`<sub>…</sub>`). `DECOR_NP` leaves `(` to a trailing `(link)`.
const TAG = '<\\/?[a-z][\\w-]*(?:\\s[^<>]*)?>'
const DECOR = `(?:[^\\p{L}\\p{N}<]|${TAG})`
const DECOR_NP = `(?:[^\\p{L}\\p{N}<(]|${TAG})`
const MADE_WITH = '(?:generated|created|written|authored|produced|drafted|made)\\s+(?:with|by|using)'

const RULES = [
  // The trailer's person IS the tool.
  new RegExp(`^\\s*(?:co-authored-by|co-developed-by|assisted-by|generated-by)\\s*:\\s*\\[?(?:${AI_NAMES})\\b`, 'iu'),
  // An AI address as an identity (`Name <addr>`), not prose naming the address.
  new RegExp(`<(?:${AI_EMAILS})>`, 'iu'),
  // A line that is ONLY a "Generated with …" note. Around the words only
  // decoration may stand (emoji, markdown, HTML tags, `[…](link)`, a dot), never
  // other words: "Generated with ✨ care" or "Made with ❤️ by Anna" stay prose.
  new RegExp(
    `^${DECOR}*${MADE_WITH}${DECOR}+(?:an?\\s+)?(?:${AI_NAMES}|ai)(?:\\s+(?:cli|agent|assistant))?${DECOR_NP}*(?:\\([^)]*\\))?${DECOR}*$`,
    'iu',
  ),
  // A line that is only a link to the tool (bare, `<…>` or `[…](…)`).
  /^\s*[-*>]*\s*(?:\[[^\]]*\]\()?<?(?:https?:\/\/)?(?:www\.)?(?:claude\.(?:ai|com)\/(?:code|claude-code)|anthropic\.com\/claude-code)\S*?>?\)?\s*$/iu,
  // The robot emoji with an AI signature: a "made with" phrase or an
  // unambiguous AI name anywhere, or any AI name standing alone with it.
  new RegExp(`🤖.*\\b(?:${MADE_WITH}\\b|(?:${STRONG_AI_NAMES})\\b)`, 'iu'),
  new RegExp(`^${DECOR}*🤖${DECOR}*(?:${AI_NAMES})\\b${DECOR}*$`, 'iu'),
]

const stripCr = (line) => (line.endsWith('\r') ? line.slice(0, -1) : line)

/**
 * Is this one line an AI trace?
 * @param {string} line
 */
export function isAiTrace(line) {
  const s = stripCr(line)
  return RULES.some((re) => re.test(s))
}

/**
 * The lines of `text` that carry an AI trace, 1-based.
 * @param {unknown} text
 * @returns {{line: number, text: string}[]}
 */
export function findAiTraces(text) {
  if (typeof text !== 'string' || text === '') return []
  const hits = []
  text.split('\n').forEach((raw, i) => {
    if (isAiTrace(raw)) hits.push({ line: i + 1, text: stripCr(raw).trim() })
  })
  return hits
}

// `git commit -v` puts the diff below this line; git drops it, so it is not ours.
const SCISSORS = /^# -+ >8 -+$/
// git's template comments (`# Please enter …`), not a `#42 Fix` subject.
const isComment = (s) => /^#(\s|$)/.test(s)
const isBlank = (s) => s.trim() === ''

/**
 * A commit message without its trace lines. Comment lines and everything below
 * the scissors line stay; the blank lines a removed block leaves (in the middle
 * or at the end) go; each kept line keeps its own line ending. The subject is
 * never removed (the next line would become the subject): a traced subject is
 * returned in `subjectTrace` for the caller to refuse.
 * @param {string} text
 * @returns {{text: string, removed: string[], subjectTrace: string|null}}
 */
export function stripAiTraces(text) {
  // Lines WITH their terminator, so CRLF and a missing final newline survive.
  const lines = text.match(/[^\n]*\n|[^\n]+$/g) ?? []
  const out = []
  const removed = []
  let subjectTrace = null
  let subjectSeen = false
  let gap = false // a line was removed since the last kept non-blank line
  let i = 0
  for (; i < lines.length; i++) {
    const raw = lines[i]
    const s = stripCr(raw.replace(/\n$/, ''))
    if (SCISSORS.test(s)) break
    const blank = isBlank(s)
    if (blank || isComment(s)) {
      if (blank && gap && (out.length === 0 || isBlank(out[out.length - 1]))) continue
      out.push(raw)
      if (!blank) gap = false
      continue
    }
    if (!subjectSeen) {
      subjectSeen = true
      if (isAiTrace(s)) subjectTrace = s.trim()
      out.push(raw)
      continue
    }
    if (isAiTrace(s)) {
      removed.push(s.trim())
      gap = true
      continue
    }
    out.push(raw)
    gap = false
  }
  if (removed.length === 0) return { text, removed, subjectTrace }
  if (gap) while (out.length && isBlank(out[out.length - 1])) out.pop()
  let body = out.join('')
  // A removed last line took the message's missing final newline with it.
  if (i === lines.length && !text.endsWith('\n')) body = body.replace(/\r?\n$/, '')
  return { text: body + lines.slice(i).join(''), removed, subjectTrace }
}

/**
 * One printable line for an error message: control chars removed (a tab
 * becomes a space), trimmed, at most `max` characters with `…`.
 * @param {unknown} s
 * @param {number} [max]
 */
export function excerpt(s, max = 160) {
  const line = [...String(s ?? '')]
    .map((c) => (c === '\t' ? ' ' : c))
    .filter((c) => c >= ' ' && c !== '\u007f' && !(c >= '\u0080' && c <= '\u009f'))
    .join('')
    .trim()
  const cps = [...line]
  return cps.length > max ? cps.slice(0, max - 1).join('') + '…' : line
}
