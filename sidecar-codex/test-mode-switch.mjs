// The mode switch of a live session (mode-switch.mjs createModes), pure: a fake
// request() stands in for codex. A turn/start that carried a switch and got no
// reply (timeout, transport) leaves the mode codex holds unknown: the next turn
// re-sends the whole policy, and the broker is never told a mode nobody knows.
import { createModes } from './mode-switch.mjs'

const failures = []
const check = (name, ok, extra) => { if (!ok) failures.push(`${name}${extra ? ` — ${extra}` : ''}`) }
const MODES = ['default', 'acceptEdits', 'plan', 'auto', 'bypassPermissions', 'dontAsk']
const told = []

// `turns`: what each turn/start does, in order — 'throw', 'busy' (an error
// reply), 'refuse' (-32602), or nothing (accepted). `configFails`: config/read errors.
function setup({ initial = 'default', turns = [], configFails = false } = {}) {
  const sent = []
  const changed = []
  const request = async (method, params) => {
    if (method === 'config/read') return configFails ? { error: { message: 'no config' } } : { result: { config: {} } }
    sent.push(params)
    const what = turns.shift()
    if (what === 'throw') throw new Error('turn/start timed out after 0.3s')
    if (what === 'busy') return { error: { code: -32600, message: 'busy' } }
    if (what === 'refuse') return { error: { code: -32602, message: 'unknown field `collaborationMode`' } }
    return { result: { turn: { id: `t${sent.length}` } } }
  }
  const ctrl = (type, data) => { if (type === '_puppeteer_mode_changed') { changed.push(data.mode); told.push(data.mode) } }
  const modes = createModes({ initial, noTools: false, env: {}, cwd: '/w', request, note: () => {}, ctrl, resumedFromPlan: false })
  return { modes, sent, changed, last: () => sent[sent.length - 1] }
}
const rejects = async (p) => { try { await p; return false } catch (e) { return /timed out/.test(e.message) } }
function p() { return { threadId: 't', input: [] } }

// a. A switch whose turn/start got no reply, then the old mode again (AC-003).
{
  const s = setup({ turns: ['throw'] })
  check('a: switch rejects', await rejects(s.modes.turnStart(p(), 'bypassPermissions')))
  check('a: mode unknown', s.modes.current === null, String(s.modes.current))
  check('a: nobody told', s.changed.length === 0, JSON.stringify(s.changed))
  await s.modes.turnStart(p(), 'default')
  check('a: approvalPolicy re-sent', s.last().approvalPolicy === 'untrusted', JSON.stringify(s.last()))
  check('a: sandboxPolicy re-sent', s.last().sandboxPolicy?.type === 'workspaceWrite', JSON.stringify(s.last()))
  check('a: default confirmed', s.modes.current === 'default' && s.changed.join() === 'default', JSON.stringify(s.changed))
}

// b. While unknown, a turn with no mode, or one the app does not know, re-asserts the last confirmed mode in full.
for (const mode of [undefined, 'bogus']) {
  const s = setup({ turns: ['throw'] })
  await s.modes.turnStart(p(), 'bypassPermissions').catch(() => {})
  await s.modes.turnStart(p(), mode)
  check(`b ${mode}: approvalPolicy`, s.last().approvalPolicy === 'untrusted', JSON.stringify(s.last()))
  check(`b ${mode}: sandboxPolicy`, s.last().sandboxPolicy?.type === 'workspaceWrite', JSON.stringify(s.last()))
  check(`b ${mode}: default confirmed`, s.modes.current === 'default' && s.changed.join() === 'default', JSON.stringify(s.changed))
}

// c. While unknown, the new mode again goes in full too.
{
  const s = setup({ turns: ['throw'] })
  await s.modes.turnStart(p(), 'bypassPermissions').catch(() => {})
  await s.modes.turnStart(p(), 'bypassPermissions')
  check('c: approvalPolicy', s.last().approvalPolicy === 'never', JSON.stringify(s.last()))
  check('c: sandboxPolicy', s.last().sandboxPolicy?.type === 'dangerFullAccess', JSON.stringify(s.last()))
  check('c: bypass confirmed', s.modes.current === 'bypassPermissions' && s.changed.join() === 'bypassPermissions', JSON.stringify(s.changed))
}

// d. While unknown, an error reply and a refused switch tell the broker nothing; a good turn clears it.
{
  const s = setup({ turns: ['throw', 'busy'] })
  await s.modes.turnStart(p(), 'bypassPermissions').catch(() => {})
  const res = await s.modes.turnStart(p(), 'default')
  check('d: error reply returned', res?.error?.message === 'busy', JSON.stringify(res))
  check('d: still unknown', s.modes.current === null && s.changed.length === 0, JSON.stringify(s.changed))
  await s.modes.turnStart(p(), 'default')
  check('d: then confirmed', s.modes.current === 'default' && s.changed.join() === 'default', JSON.stringify(s.changed))
}
{
  const s = setup({ initial: 'bypassPermissions', turns: ['throw'], configFails: true })
  await s.modes.turnStart(p(), 'plan').catch(() => {})
  const res = await s.modes.turnStart(p(), 'default')
  check('d: refused switch returned', /not changed to default/.test(res?.error?.message || ''), JSON.stringify(res))
  check('d: refused switch tells nobody', s.modes.current === null && s.changed.length === 0, JSON.stringify(s.changed))
}

// e. The collaboration-mode retry path: the retry gets no reply.
{
  const s = setup({ initial: 'plan', turns: ['refuse', 'throw'] })
  check('e: retry rejects', await rejects(s.modes.turnStart(p(), 'default', { model: 'm' })))
  check('e: two sends', s.sent.length === 2 && 'collaborationMode' in s.sent[0] && !('collaborationMode' in s.sent[1]), JSON.stringify(s.sent))
  check('e: mode unknown', s.modes.current === null && s.changed.length === 0, JSON.stringify(s.changed))
}

// f. Unchanged behaviour outside the unknown state.
{
  const s = setup({ turns: ['throw'] })
  check('f: same-mode reject', await rejects(s.modes.turnStart(p(), 'default')))
  check('f: mode kept', s.modes.current === 'default', String(s.modes.current))
  await s.modes.turnStart(p(), 'default')
  check('f: no override on a same-mode turn', !('approvalPolicy' in s.last()) && !('sandboxPolicy' in s.last()), JSON.stringify(s.last()))
  await s.modes.turnStart(p(), 'acceptEdits')
  check('f: same sandbox kind sends approvalPolicy only', s.last().approvalPolicy === 'on-request' && !('sandboxPolicy' in s.last()), JSON.stringify(s.last()))
  check('f: acceptEdits told', s.changed.join() === 'acceptEdits', JSON.stringify(s.changed))
}
{
  const s = setup({ turns: ['busy'] })
  await s.modes.turnStart(p(), 'bypassPermissions')
  check('f: error reply tells the old mode', s.modes.current === 'default' && s.changed.join() === 'default', JSON.stringify(s.changed))
}

// h. A switch to Plan that got no reply may have left codex's Plan template on
// the thread: the next non-plan turn ends it, as leaving Plan does.
{
  const s = setup({ turns: ['throw'] })
  await s.modes.turnStart(p(), 'plan', { model: 'm' }).catch(() => {})
  check('h: plan sent', s.last().collaborationMode?.mode === 'plan', JSON.stringify(s.last()))
  await s.modes.turnStart(p(), 'default', { model: 'm' })
  check('h: plan template ended', s.last().collaborationMode?.mode === 'default', JSON.stringify(s.last()))
  check('h: default re-sent whole', s.last().approvalPolicy === 'untrusted' && s.last().sandboxPolicy?.type === 'workspaceWrite', JSON.stringify(s.last()))
  await s.modes.turnStart(p(), 'default', { model: 'm' })
  check('h: ended once', !('collaborationMode' in s.last()), JSON.stringify(s.last()))
}

// g. No _puppeteer_mode_changed ever carried anything but a known mode (AC-004).
check('g: every told mode is known', told.length > 0 && told.every((m) => MODES.includes(m)), JSON.stringify(told))

if (failures.length) {
  console.error(`mode-switch: ${failures.length} failure(s)\n  ${failures.join('\n  ')}`)
  process.exit(1)
}
console.log('mode-switch: ok')
