// Discord message / thread links (Threads › Add): the same strict rules as
// `src-tauri/src/slack_threads/discord/link.rs`, checked against the same vectors
// (`fixtures/link_vectors.json`). The dialog only uses it to route the link and flag it early;
// the backend parses it again. Snowflakes stay strings (they pass 2^53). Kept free of Vue /
// Tauri / `@/` imports for `node --test`.

export type DiscordLinkResult =
  | { ok: true; guild: string; channel: string; message: string | null }
  | { ok: false; code: 'discord_invalid_link' | 'discord_dm_unsupported' }

const HOSTS = ['discord.com', 'ptb.discord.com', 'canary.discord.com', 'discordapp.com']
const U64_MAX = '18446744073709551615'

/** Unicode `White_Space` at both ends, like Rust's `str::trim`. */
const EDGE_SPACE = /^\p{White_Space}+|\p{White_Space}+$/gu

/** 15–20 digits, no leading zero, at most u64::MAX (equal lengths compare as strings). */
function isSnowflake(s: string): boolean {
  return /^[1-9][0-9]{14,19}$/.test(s) && (s.length < 20 || s <= U64_MAX)
}

/** `[host, rest]` when the link names one of the Discord hosts; `null` otherwise. */
function splitHost(input: string): [string, string] | null {
  const s = input.replace(EDGE_SPACE, '')
  const lower = s.toLowerCase()
  let rest: string
  if (lower.startsWith('https://')) rest = s.slice(8)
  else if (lower.startsWith('http://')) rest = s.slice(7)
  else if (s.includes('://')) return null
  else rest = s
  const end = rest.search(/[/?#]/)
  const host = end < 0 ? rest : rest.slice(0, end)
  // ASCII case only, like Rust's eq_ignore_ascii_case.
  const asciiLower = host.replace(/[A-Z]/g, (c) => c.toLowerCase())
  return HOSTS.includes(asciiLower) ? [host, end < 0 ? '' : rest.slice(end)] : null
}

/** Whether the Add dialog should treat the text as a Discord link (host only). */
export function isDiscordLink(input: string): boolean {
  return splitHost(input) !== null
}

export function parseDiscordLink(input: string): DiscordLinkResult {
  const invalid = { ok: false, code: 'discord_invalid_link' } as const
  const split = splitHost(input)
  if (!split) return invalid
  let path = split[1]
  if (/[?#]/.test(path) || !path.startsWith('/')) return invalid
  path = path.slice(1)
  if (path.endsWith('/')) path = path.slice(0, -1)
  const segs = path.split('/')
  if (segs.some((x) => x === '') || segs[0] !== 'channels' || segs.length < 3 || segs.length > 4) return invalid
  if (segs[1] === '@me') return { ok: false, code: 'discord_dm_unsupported' }
  if (!segs.slice(1).every(isSnowflake)) return invalid
  return { ok: true, guild: segs[1], channel: segs[2], message: segs[3] ?? null }
}
