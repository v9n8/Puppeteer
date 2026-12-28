// Claude-style slash commands on Codex. The app-server has its own calls for
// `/compact` and `/review`; sent to turn/start, the model would only read the
// words. Each call starts a turn of its own, which ends on turn/completed like
// any other, so main.mjs runs it in place of turn/start and changes nothing else.
import { codexCaps, unknownMethod } from './codex-caps.mjs'
import { MODES } from './mode-switch.mjs'

// Claude commands Codex has no app-server call for (kept in step with
// codexUnsupportedSlash in src/lib/slashCommand.ts).
const UNSUPPORTED = new Set(['init', 'clear', 'usage', 'status', 'diff', 'mcp', 'help', 'new'])
// Set in Puppeteer's model picker, which sends them with every turn/start (kept
// in step with puppeteerOwnedSlash in src/lib/slashCommand.ts). Reaches here
// only from a path that skips the desktop composer (the Controller, a queue).
const RUN_OPTIONS = new Set(['model', 'effort'])
// Puppeteer's side chat: the desktop composer sends `/btw <question>` there
// (kept in step with SIDE_CHAT_SLASH in src/lib/slashCommand.ts).
const SIDE_CHAT = 'btw'

// A prompt that is exactly `/name [args]`, as the call to make instead of turn/start:
//   null                              not a command handled here: turn/start as before
//   { name, method, params, ignored? } the call; `ignored`: text it cannot take
//   { notice }                        nothing to call: say so, start no turn
// Only the exact lower-case word counts, so a path or a sentence stays a prompt.
// `policyPerTurn`: the thread does not hold this run's permission mode, only
// turn/start carries it (main.mjs policyOnEveryTurn).
export function slashCall(text, threadId, caps = codexCaps(process.env.PUPPETEER_CODEX_VERSION), policyPerTurn = false) {
  const m = /^\/([a-z-]+)(?:\s+([\s\S]*))?$/.exec(String(text ?? '').trim())
  if (!m) return null
  const [, name, rest = ''] = m
  const arg = rest.trim()
  let call
  if (name === 'compact') {
    // 0.154's thread/compact/start takes the thread id and nothing else.
    call = { method: 'thread/compact/start', params: { threadId } }
    if (arg) call.ignored = arg
  } else if (name === 'review') {
    // review/start takes no permission mode, and the reviewer runs commands
    // under the mode the thread holds: refused when that is not this prompt's
    // (reviewModeNotice), or when only turn/start carries it.
    if (policyPerTurn) return { notice: '⚠ This Codex does not keep the permission mode on the thread, so /review was not started. Ask for the review in a message instead.' }
    // Inline delivery (the default; detached is deprecated). Free text is the
    // custom reviewer's instructions, which read "against main" and the like.
    const target = arg ? { type: 'custom', instructions: arg } : { type: 'uncommittedChanges' }
    call = { method: 'review/start', params: { threadId, target } }
  } else if (RUN_OPTIONS.has(name)) {
    return { notice: `⚠ Change the ${name} in Puppeteer's model picker: /${name} was not sent to the model.` }
  } else if (name === SIDE_CHAT) {
    return { notice: '⚠ /btw opens the Side chat in Puppeteer\'s desktop composer: nothing was sent to the model.' }
  } else if (UNSUPPORTED.has(name)) {
    return { notice: `⚠ Codex has no /${name}: nothing was sent to the model.` }
  } else {
    return null
  }
  if (caps[call.method] === false) return { notice: missing(name, call.method) }
  return { name, ...call }
}

// The notice a steer gets instead of turn/steer, or null. A notice-only command
// (`/model`, `/usage`…) is answered as startTurn answers it, so the model never
// reads it. `/compact` and `/review` start a turn of their own, which cannot run
// inside one, so the user resends them when the turn ends (caps `{}` keeps them
// calls here, whatever this codex has).
export function steerNotice(text) {
  const call = slashCall(text, null, {})
  if (call?.method) return `⚠ /${call.name} cannot run inside a turn: send it again as a message when the turn ends.`
  return call?.notice ?? null
}

// The notice that refuses a review under another mode than the prompt's, or
// null. The thread holds `current` (null: unknown since a switch got no reply);
// a prompt's mode applies only with a turn/start. A missing or unknown mode
// keeps the one in force, as in modes.turnStart.
export function reviewModeNotice(call, mode, current) {
  if (call?.method !== 'review/start') return null
  if (current != null && (!MODES.has(mode) || mode === current)) return null
  return '⚠ /review was not started: Codex may not hold the permission mode you picked yet (it applies with your next message), and the reviewer would run commands under the old one. Send a message first, then /review.'
}

// Sends `call`. Resolves to the app-server's reply, as request() does, or to
// { notice }, already logged, when there is nothing to call, this codex does
// not know the method, or the review would run under another mode than the
// prompt's (`modes`: the session's createModes); the caller then ends the
// prompt with no turn.
export async function sendSlash(call, { request, note, out, images, mode, modes }) {
  const refusal = reviewModeNotice(call, mode, modes?.current)
  if (refusal) call = { notice: refusal }
  if (!call.notice) {
    if (call.ignored) note('Codex compacts without instructions: the text after /compact was not used.')
    if (images?.length) note(`Codex takes no images with /${call.name}: the attached images were not sent.`)
    const res = await request(call.method, call.params)
    if (!unknownMethod(res, call.method)) {
      // Said once the compaction is accepted, for a codex that streams no
      // contextCompaction item; a refused one would leave it with no result to clear it.
      if (!res?.error && call.method === 'thread/compact/start') out({ type: 'system', subtype: 'status', status: 'compacting' })
      return res
    }
    call = { notice: missing(call.name, call.method) }
  }
  note(call.notice, 'warn')
  return call
}

// How an item is shown: the reviewer's verdict as the turn's answer. The
// review's start marker stays hidden.
export function shownItem(item) {
  return item?.type === 'exitedReviewMode' && typeof item.review === 'string'
    ? { id: item.id, type: 'agentMessage', text: item.review, phase: 'final_answer' }
    : item
}

const missing = (name, method) => `⚠ This Codex has no ${method}, so /${name} did nothing. Update Codex to use it from Puppeteer.`
