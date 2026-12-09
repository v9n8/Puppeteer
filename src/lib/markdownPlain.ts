// A note line as plain text, for titles and list previews (the Notes list, the panel
// heading, pickers, the Remote Controller preview): one rule everywhere so a note reads
// the same in each. Only markers that come in pairs are dropped, so `2*3=6`, `~/path`
// and `__init__.py` stay as typed. Kept free of Vue / `@/` imports so `node --test`
// can load it. Search runs on the raw text, never on this.

// Code spans and URLs are set aside first: what is inside them is never unwrapped
// further, so `https://ex.com/a_b_c?x=_y_` keeps its underscores. As in GitHub's
// autolinks, trailing punctuation and `_` / `~` are not part of a URL, so a pair
// closing right after it (`_see https://x.com_`) still closes.
const CODE_SPAN = /(`+)(.+?)\1(?!`)/g
const URL = /https?:\/\/[^\s`*<>()[\]]*[^\s`*<>()[\]_~.,:;!?]/g
const HELD = /\uE000(\d+)\uE001/g
// Opening marker after a non-word char, closing one before a non-word char; `.x` after
// the closing one is a file extension, not the end of a sentence.
const STAR = /(^|[^\w*])(\*{1,3})(?=[^\s*])([^*]*?[^\s*])\2(?![\w*]|\.\w)/g
const UNDERSCORE = /(^|[^\w_])(_{1,3})(?=[^\s_])([^_]*?[^\s_])\2(?![\w_]|\.\w)/g
const STRIKE = /~~(?=[^\s~])([^~]*?[^\s~])~~/g
// Link text holds no `[` and the target one level of parens (`b_(c)`): each `[` or
// `(` then ends a failed match early instead of rescanning the rest of the line.
const LINK = /!?\[([^\][]*)\]\((?:[^()]|\([^()]*\))*\)/g
// A title or preview shows a few hundred chars at most; the regexes above are
// quadratic on crafted input (`![` × 25k), so only this much of a line is read.
const MAX_LINE = 2000
// Nesting deeper than this is left as typed rather than cost one pass per level.
const MAX_PASSES = 4

/** Inline markers out of one line: `**x**`, `*x*`, `_x_`, `` `x` ``, `~~x~~`, `[x](y)` → x. */
export function plainInline(line: string): string {
  const held: string[] = []
  const hold = (text: string) => {
    held.push(text)
    return `\uE000${held.length - 1}\uE001`
  }
  let out = line.slice(0, MAX_LINE)
    .replace(CODE_SPAN, (_, _ticks: string, code: string) => hold(code.trim()))
    .replace(URL, hold)
  out = out.replace(LINK, '$1')
  // Again until stable: nested pairs (`**a _b_ c**`) open one level per pass.
  for (let before = '', pass = 0; before !== out && pass < MAX_PASSES; pass++) {
    before = out
    out = out.replace(STAR, '$1$3').replace(UNDERSCORE, '$1$3').replace(STRIKE, '$1')
  }
  // Text that already held such a sentinel (Private Use chars) is left as it was.
  return out.replace(HELD, (m, i: string) => held[Number(i)] ?? m).trim()
}

/** One line as plain text: block markers (checklist, bullet, number, heading, quote) and inline ones. */
export function plainLine(line: string): string {
  // A code fence line is markup only.
  if (/^\s*(```|~~~)/.test(line)) return ''
  return plainInline(line
    .replace(/^\s*[-*+]\s+\[[ xX]\]\s*/, '') // checklist marker
    .replace(/^\s*[-*+]\s+/, '') // bullet
    // Numbered, up to 999: a 4-digit lead is far more often a year (`2026. Plan`) than item 1000.
    .replace(/^\s*\d{1,3}[.)]\s+/, '')
    .replace(/^\s*#{1,6}\s+/, '') // heading
    .replace(/^\s*>\s?/, '')) // quote
}

/** Every line of `text` as plain text, empty ones dropped. */
export function plainLines(text: string): string[] {
  return text.split('\n').map(plainLine).filter(Boolean)
}
