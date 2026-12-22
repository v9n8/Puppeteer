// Telegram message links (Threads › Add from a Telegram bot): the same strict rules as
// `src-tauri/src/slack_threads/telegram/bot_link.rs`, checked against the same vectors
// (`fixtures/link_vectors.json`). The dialog only uses it to enable Add early; the backend
// parses the link again. Kept free of Vue / Tauri / `@/` imports for `node --test`.

export interface TelegramLink {
  /** `t.me/c/<chat>`: a private group's id (the thread key's peer). */
  chatId: number | null
  /** `t.me/<username>`: a public group. */
  username: string | null
  topic: number | null
  message: number
}

/** Digits without a leading zero, above 0, at most 2^53 − 1. */
function number(s: string): number | null {
  if (!/^[1-9][0-9]{0,15}$/.test(s)) return null
  const n = Number(s)
  return Number.isSafeInteger(n) ? n : null
}

const USERNAME = /^[A-Za-z][A-Za-z0-9_]{3,31}$/

/** Unicode `White_Space` at both ends, like Rust's `str::trim` (JS `trim` also drops U+FEFF and keeps U+0085). */
const EDGE_SPACE = /^\p{White_Space}+|\p{White_Space}+$/gu

export function parseTelegramLink(input: string): TelegramLink | null {
  const s = input.replace(EDGE_SPACE, '')
  const lower = s.toLowerCase()
  let rest: string
  if (lower.startsWith('https://')) rest = s.slice(8)
  else if (lower.startsWith('http://')) rest = s.slice(7)
  else if (s.includes('://')) return null
  else rest = s
  if (rest.includes('#')) return null
  const hostEnd = rest.search(/[/?]/)
  const host = (hostEnd < 0 ? rest : rest.slice(0, hostEnd)).toLowerCase()
  if (host !== 't.me' && host !== 'telegram.me') return null
  const after = hostEnd < 0 ? '' : rest.slice(hostEnd)
  const q = after.indexOf('?')
  const rawPath = q < 0 ? after : after.slice(0, q)
  const query = q < 0 ? null : after.slice(q + 1)
  if (!rawPath.startsWith('/')) return null
  let path = rawPath.slice(1)
  if (path.endsWith('/')) path = path.slice(0, -1)
  const segs = path.split('/')
  if (segs.some((x) => x === '')) return null

  let link: TelegramLink
  if (segs.length === 3 && segs[0] === 'c') {
    const [chat, id] = [number(segs[1]), number(segs[2])]
    if (chat === null || id === null) return null
    link = { chatId: chat, username: null, topic: null, message: id }
  } else if (segs.length === 4 && segs[0] === 'c') {
    const [chat, topic, id] = [number(segs[1]), number(segs[2]), number(segs[3])]
    if (chat === null || topic === null || id === null) return null
    link = { chatId: chat, username: null, topic, message: id }
  } else if (segs.length === 2 && USERNAME.test(segs[0])) {
    const id = number(segs[1])
    if (id === null) return null
    link = { chatId: null, username: segs[0], topic: null, message: id }
  } else {
    return null
  }

  if (query !== null) {
    let thread: number | null = null
    let comment: number | null = null
    for (const pair of query.split('&')) {
      const eq = pair.indexOf('=')
      if (eq < 0) return null
      const [k, v] = [pair.slice(0, eq), number(pair.slice(eq + 1))]
      if (v === null) return null
      if (k === 'thread' && thread === null) thread = v
      else if (k === 'comment' && comment === null) comment = v
      else return null
    }
    if (thread !== null) {
      if (link.topic !== null && link.topic !== thread) return null
      link.topic = thread
    }
    if (comment !== null) link.message = comment
  }
  return link
}
