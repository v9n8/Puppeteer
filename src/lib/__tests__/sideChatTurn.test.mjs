// Unit tests for lib/sideChatTurn.ts (SE-55): a side chat whose turn is over but
// whose process lives on for background tasks shows "waiting", not a running turn.
// Run: node --test src/lib/__tests__/sideChatTurn.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { register } from 'node:module'

// sideChat.ts imports siblings without an extension (Vite style); resolve
// those to `.ts` so Node's type stripping can load the module graph.
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { sideBgCount, sideTurn, sideTurnBusy, sideTurnSettled } = await import('../sideChatTurn.ts')
const { sideChatCanSend } = await import('../sideChat.ts')

const bash = { taskId: 't1', taskType: 'local_bash', description: 'wait for the job', subagentType: null }
const monitor = { taskId: 't2', taskType: 'monitor', description: 'watch the log', subagentType: null }
const src = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

test('sideTurn: idle without a live process, waiting only when the turn is over and tasks remain', () => {
  assert.equal(sideTurn('done', null), 'idle')
  assert.equal(sideTurn(undefined, undefined), 'idle')
  assert.equal(sideTurn('cancelled', { turnDone: true, tasks: [bash] }), 'idle')
  // No snapshot yet: treated as a turn in progress (never Send into one that may still run).
  assert.equal(sideTurn('running', null), 'turn')
  assert.equal(sideTurn('running', undefined), 'turn')
  assert.equal(sideTurn('running', { turnDone: false, tasks: [bash] }), 'turn')
  assert.equal(sideTurn('running', { turnDone: true, tasks: [bash] }), 'waiting')
  // Turn over, no task left: the process is about to close; a message could race that.
  assert.equal(sideTurn('running', { turnDone: true, tasks: [] }), 'turn')
})

test('sideTurnBusy: only a turn blocks Send; the waiting state sends at once', () => {
  assert.equal(sideTurnBusy('turn'), true)
  assert.equal(sideTurnBusy('waiting'), false)
  assert.equal(sideTurnBusy('idle'), false)
  const ok = { hasSide: true, text: 'still there?', sending: false, held: false }
  assert.equal(sideChatCanSend({ ...ok, sideRunning: sideTurnBusy(sideTurn('running', { turnDone: true, tasks: [bash] })) }), true)
  assert.equal(sideChatCanSend({ ...ok, sideRunning: sideTurnBusy(sideTurn('running', { turnDone: false, tasks: [] })) }), false)
  assert.equal(sideChatCanSend({ ...ok, sideRunning: sideTurnBusy(sideTurn('running', null)) }), false)
})

test('sideBgCount: the tasks left in the waiting state, else 0', () => {
  assert.equal(sideBgCount('running', { turnDone: true, tasks: [bash, monitor] }), 2)
  assert.equal(sideBgCount('running', { turnDone: false, tasks: [bash, monitor] }), 0)
  assert.equal(sideBgCount('running', null), 0)
  assert.equal(sideBgCount('done', { turnDone: true, tasks: [bash] }), 0)
})

test('sideTurnSettled: at the turn end, and when the process closes after waiting', () => {
  assert.equal(sideTurnSettled('turn', 'waiting'), true)
  assert.equal(sideTurnSettled('turn', 'idle'), true)
  assert.equal(sideTurnSettled('waiting', 'idle'), true)
  assert.equal(sideTurnSettled('waiting', 'turn'), false)
  assert.equal(sideTurnSettled('idle', 'turn'), false)
  assert.equal(sideTurnSettled(undefined, 'idle'), false)
  assert.equal(sideTurnSettled('turn', 'turn'), false)
  assert.equal(sideTurnSettled('idle', 'idle'), false)
})

test('wiring: the tab shows a spinner for a turn and an hourglass while waiting', () => {
  const tabs = src('../../components/sessions/SideChatTabs.vue')
  assert.match(tabs, /<Spinner v-else-if="tabTurn\(at\) === 'turn'"[^>]*t\('run\.sideChat\.running'\)/)
  assert.match(tabs, /<Hourglass v-else-if="tabTurn\(at\) === 'waiting'"[^>]*:aria-label="t\('run\.waitingBackground'\)"/)
  assert.match(tabs, /:title="tabTitle\(at\)"/)
  assert.match(tabs, /tabTurn\(at\) === 'waiting' \? `\$\{titleOf\(at\)\} — \$\{t\('run\.waitingBackground'\)\}`/)
})

test('wiring: the composer swaps Stop for Send while waiting and offers one way to end the tasks', () => {
  const composer = src('../../components/sessions/SideChatComposer.vue')
  assert.match(composer, /<Button v-if="sideTurnBusy\(sideTurnNow\)" variant="outline"[^>]*@click="stop">/)
  assert.match(composer, /sideRunning: sideTurnBusy\(sideTurnNow\.value\), held:/)
  const line = composer.slice(composer.indexOf(`v-if="sideTurnNow === 'waiting'"`))
  assert.ok(line.length > 0 && composer.includes(`v-if="sideTurnNow === 'waiting'"`))
  assert.match(line, /^[^]*?t\('run\.sideChat\.waitingBackground', \{ count: sideBgTasks \}\)/)
  // Disabled while a Send goes out: a click then would kill the turn just started.
  assert.match(line, /^[^]*?:title="t\('run\.sideChat\.stopBackgroundTip'\)"\s+:disabled="!!tab\?\.sending"\s+@click="stop"\s*>\s*\{\{ t\('run\.sideChat\.stopBackground'\) \}\}/)
  assert.match(composer, /:title="sideTurnNow === 'waiting' \? t\('run\.sendNowTitle'\) : t\('run\.sideChat\.keysHint'\)"/)
  assert.match(composer, /watch\(sideTurnNow, \(now, was\) => \{\s*if \(sideTurnSettled\(was, now\)\) void mention\.ensureProjectFiles\(true\)/)
  assert.doesNotMatch(composer, /\bsideRunning\.value\b|v-if="sideRunning"/)
})

test('wiring: the log is not "running" while waiting; useSideChat sends, re-reads and still stops on hide', () => {
  const panel = src('../../components/sessions/SideChatPanel.vue')
  assert.match(panel, /:running="sideTurnNow === 'turn'"/)
  const chat = src('../../components/sessions/useSideChat.ts')
  assert.match(chat, /sideRunning: sideTurnBusy\(tabTurn\(tab\)\),/)
  // The send goes through sideSend (resume-and-retry, status restore): the noted turn is its job.
  assert.match(chat, /await sideSend\(before, \{/)
  assert.match(chat, /send: \(\) => runsStore\.sendUserMessage\(s\.id, /)
  assert.match(chat, /noteTurnSent: \(\) => live\.noteTurnSent\(s\.id\)/)
  assert.doesNotMatch(chat, /live\.setStatus\(s\.id, before\)/)
  assert.match(chat, /const drop = sideWithoutEcho\(live\.sessions\.get\(s\.id\)\?\.entries \?\? \[\], sent, here \? liveMark : 0\)/)
  // The delayed re-read is dropped when a message went out while it was read.
  assert.match(chat, /watch\(sideTurnNow, \(now, was\) => \{[\s\S]*?sideTurnSettled\(was, now\)[\s\S]*?setTimeout\([\s\S]*?const settled = \(\) => sideTurnNow\.value !== 'turn' && !tab\.value\?\.sending[\s\S]*?if \(side\.value\?\.id === s\.id && settled\(\)\) void loadHistory\(s, settled\)[\s\S]*?SIDE_LOG_SETTLE_MS\)/)
  assert.match(chat, /async function loadHistory\(s: SideChat, current = \(\) => true\) \{[\s\S]*?if \(side\.value\?\.id !== s\.id \|\| !current\(\)\) return/)
  assert.doesNotMatch(chat, /watch\(sideRunning,/)
  // Hide and trash still end a live side run, waiting or not: a hidden side chat keeps no background work.
  assert.match(chat, /for \(const at of st\.tabs\.filter\(tabRunning\)\) await stopTurn\(at\.side!\)/)
  assert.match(chat, /sideChatTabsOnHide\(st\.tabs, st\.activeKey, tabRunning, hasDraft\)/)
  assert.match(chat, /if \(tabRunning\(at\)\) await stopTurn\(s\)/)
})

test('i18n: the new side chat strings exist in en and vi', () => {
  for (const lang of ['en', 'vi']) {
    const side = JSON.parse(src(`../../i18n/locales/${lang}/run.json`)).sideChat
    for (const key of ['waitingBackground', 'stopBackground', 'stopBackgroundTip']) {
      assert.equal(typeof side[key], 'string', `${lang} run.sideChat.${key}`)
    }
    assert.match(side.waitingBackground, /\{count\}/)
  }
})
