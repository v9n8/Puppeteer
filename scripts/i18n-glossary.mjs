/**
 * Glossary rule for the Vietnamese locale: some terms (Session, Project, Skill…)
 * stay in English, and a vi message that uses a Vietnamese translation of one
 * of them is reported. The term list lives in i18n-glossary.json next to this
 * file; check-i18n-messages.mjs runs the rule during `pnpm build:vite`.
 * The glossary's `spelling` list also fixes one spelling for words Vietnamese
 * writes two ways (hủy / huỷ): the other form is reported.
 *
 * Kept free of file IO so the unit test can feed it any glossary
 * (src/lib/__tests__/i18nGlossary.test.mjs).
 */

// JS `\b` only knows ASCII letters, so "phiên" would "end" inside "phiên" itself
// (ê is not \w). A word edge is anything that is not a Unicode letter, combining
// mark, digit or underscore.
const WORD_CHAR = '[\\p{L}\\p{M}\\p{N}_]'

/** The mask written over a span once a phrase claims it; not a word char. */
const MASK = '\0'

function escapeRegExp(text) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

/**
 * Every phrase that applies to one message, longest first, with exceptions
 * ahead of banned words of the same length. Each phrase masks the span it
 * matches, so "phân nhánh" (Fork) is not reported again as "nhánh" (Branch),
 * and an exception such as "phiên bản" hides its "phiên" from the Session rule.
 */
function phrasesFor(glossary, key) {
  const list = []
  for (const { term, banned = [], ignore = [] } of glossary.terms) {
    for (const phrase of banned) list.push({ phrase, term })
    for (const phrase of ignore) list.push({ phrase, term: null })
  }
  for (const entry of glossary.allow ?? []) {
    if (entry.key === key) list.push({ phrase: entry.phrase, term: null })
  }
  return list.sort((a, b) => b.phrase.length - a.phrase.length || (a.term ? 1 : 0) - (b.term ? 1 : 0))
}

/**
 * The banned translations in one vi message, as `{ word, term }` where `word`
 * is the text as written (keeps its case) and `term` the English term to use.
 * `key` is `<namespace>.<dotted.key>`; it selects the `allow` entries.
 */
export function findBannedTerms(message, glossary, key) {
  let text = message.normalize('NFC')
  const hits = []
  for (const { phrase, term } of phrasesFor(glossary, key)) {
    const pattern = new RegExp(
      `(?<!${WORD_CHAR})${escapeRegExp(phrase.normalize('NFC'))}(?!${WORD_CHAR})`,
      'giu',
    )
    text = text.replace(pattern, (match) => {
      if (term) hits.push({ word: match, term })
      return MASK.repeat(match.length)
    })
  }
  return hits
}

// An English word glued to these is code, not prose: a path (`~/.claude`), a CLI
// flag (`-json`), a scope (`channels:history`) or a placeholder (`{note}`).
const EN_EDGE = `(?:${WORD_CHAR}|[-:./\`{}@~\\\\])`

/**
 * The English UI words in one vi message that must be translated, as
 * `{ word, use }` where `use` is the Vietnamese to write instead. Words inside
 * `code` or {placeholders} never count; an entry's `ignore` phrases and the
 * message's `allow` phrases mask their span first, longest first.
 */
export function findEnglishWords(message, glossary, key) {
  let text = message.normalize('NFC').replace(/`[^`]*`|\{[^}]*\}/g, (span) => MASK.repeat(span.length))
  const list = []
  for (const { word, use, ignore = [] } of glossary.english ?? []) {
    list.push({ phrase: word, use })
    for (const phrase of ignore) list.push({ phrase, use: null })
  }
  for (const entry of glossary.allow ?? []) {
    if (entry.key === key) list.push({ phrase: entry.phrase, use: null })
  }
  list.sort((a, b) => b.phrase.length - a.phrase.length || (a.use ? 1 : 0) - (b.use ? 1 : 0))
  const hits = []
  for (const { phrase, use } of list) {
    const pattern = new RegExp(`(?<!${EN_EDGE})${escapeRegExp(phrase)}(?!${EN_EDGE})`, 'giu')
    text = text.replace(pattern, (match) => {
      if (use) hits.push({ word: match, use })
      return MASK.repeat(match.length)
    })
  }
  return hits
}

/** `use` written in the case of `written`: "HỦY" → "HUỶ", "Xóa" → "Xoá". */
function sameCase(written, use) {
  if (written === written.toUpperCase()) return use.toUpperCase()
  if (written[0] === written[0].toUpperCase()) return use[0].toUpperCase() + use.slice(1)
  return use
}

/**
 * The words in one vi message written in a spelling other than the agreed one,
 * as `{ word, use }` where `word` is the text as written and `use` the agreed
 * spelling in the same case. Whole words only, so "thủy" never matches "hủy".
 */
export function findMisspellings(message, glossary) {
  const text = message.normalize('NFC')
  const hits = []
  for (const { word, use } of glossary.spelling ?? []) {
    const pattern = new RegExp(`(?<!${WORD_CHAR})${escapeRegExp(word.normalize('NFC'))}(?!${WORD_CHAR})`, 'giu')
    for (const [match] of text.matchAll(pattern)) hits.push({ word: match, use: sameCase(match, use.normalize('NFC')) })
  }
  return hits
}
