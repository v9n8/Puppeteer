// A note line as plain text, for titles and list previews (the Notes list, the panel
// heading, pickers, the Remote Controller preview): one rule everywhere so a note reads
// the same in each. Only markers that come in pairs are dropped, so `2*3=6`, `~/path`
// and `__init__.py` stay as typed. Kept free of Vue / `@/` imports so `node --test`
// can load it. Search runs on the raw text, never on this.

// Code spans are set aside first: what is inside them is never unwrapped further.
const CODE_SPAN = /(`+)(.+?)\1(?!`)/g
const HELD = /\uE000(\d+)\uE001/g
// Opening marker after a non-word char, closing one before a non-word char; `.x` after
// the closing one is a file extension, not the end of a sentence.
const STAR = /(^|[^\w*])(\*{1,3})(?=[^\s*])([^*]*?[^\s*])\2(?![\w*]|\.\w)/g
const UNDERSCORE = /(^|[^\w_])(_{1,3})(?=[^\s_])([^_]*?[^\s_])\2(?![\w_]|\.\w)/g
const STRIKE = /~~(?=[^\s~])([^~]*?[^\s~])~~/g
const LINK = /!?\[([^\]]*)\]\([^)]*\)/g

/** Inline markers out of one line: `**x**`, `*x*`, `_x_`, `` `x` ``, `~~x~~`, `[x](y)` → x. */
export function plainInline(line: string): string {
  const held: string[] = []
  let out = line.replace(CODE_SPAN, (_, _ticks: string, code: string) => {
    held.push(code.trim())
    return `\uE000${held.length - 1}\uE001`
  })
  out = out.replace(LINK, '$1')
  // Again until stable: nested pairs (`**a _b_ c**`) open one level per pass.
  for (let before = ''; before !== out; ) {
    before = out
    out = out.replace(STAR, '$1$3').replace(UNDERSCORE, '$1$3').replace(STRIKE, '$1')
  }
  return out.replace(HELD, (_, i: string) => held[Number(i)]).trim()
}

/** One line as plain text: block markers (checklist, bullet, number, heading, quote) and inline ones. */
export function plainLine(line: string): string {
  // A code fence line is markup only.
  if (/^\s*(```|~~~)/.test(line)) return ''
  return plainInline(line
    .replace(/^\s*[-*+]\s+\[[ xX]\]\s*/, '') // checklist marker
    .replace(/^\s*[-*+]\s+/, '') // bullet
    .replace(/^\s*\d+[.)]\s+/, '') // numbered
    .replace(/^\s*#{1,6}\s+/, '') // heading
    .replace(/^\s*>\s?/, '')) // quote
}

/** Every line of `text` as plain text, empty ones dropped. */
export function plainLines(text: string): string[] {
  return text.split('\n').map(plainLine).filter(Boolean)
}
