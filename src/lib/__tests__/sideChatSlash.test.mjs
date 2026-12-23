// A `/btw` typed in the composer (useSideChatSlash): refused with a toast and
// the draft kept, or its text cleared at once and the question handed to the
// side chat; a question that did not go out comes back into an empty composer.
// Loads the real useSideChatSlash, imports rewritten to absolute paths.
// Run: node --test src/lib/__tests__/sideChatSlash.test.mjs
import { test, after } from 'node:test'
import assert from 'node:assert/strict'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { register } from 'node:module'
import { fileURLToPath, pathToFileURL } from 'node:url'

// sideChat.ts imports siblings without an extension (Vite style).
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

const root = fileURLToPath(new URL('../../../', import.meta.url))
const u = (p) => pathToFileURL(path.join(root, p)).href
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'side-chat-slash-'))
after(() => fs.rmSync(tmp, { recursive: true, force: true }))
const file = path.join(tmp, 'useSideChatSlash.ts')
fs.writeFileSync(file, fs.readFileSync(path.join(root, 'src/components/sessions/useSideChatSlash.ts'), 'utf8')
  .replace(/^import type .*$/gm, '')
  .replace("from '@/lib/slashCommand'", `from '${u('src/lib/slashCommand.ts')}'`)
  .replace("from '@/lib/sideChat'", `from '${u('src/lib/sideChat.ts')}'`))
const { useSideChatSlash } = await import(pathToFileURL(file).href)

const settle = () => new Promise((r) => setTimeout(r, 10))

function setup({ run = { status: 'done', engine: 'claude' }, popout = false, bound = true, answer = true } = {}) {
  const errors = [], asked = []
  const core = {
    t: (k) => k, toast: { error: (m) => errors.push(m) },
    currentRun: { value: run }, currentRunId: { value: 'run-1' }, isSessionWindow: popout,
  }
  const input = { value: '' }
  const s = useSideChatSlash(core, input)
  if (bound) s.bindSideChatAsk(async (q) => { asked.push(q); return answer })
  return { s, core, input, errors, asked }
}

test('usable: the text is cleared at once and the question goes to the side chat', async () => {
  for (const engine of ['claude', 'codex']) {
    const r = setup({ run: { status: 'running', engine } })
    r.input.value = '/btw why is CI red?'
    r.s.askFromSlash(r.input.value)
    assert.equal(r.input.value, '', engine)
    await settle()
    assert.deepEqual([r.asked, r.errors], [['why is CI red?'], []], engine)
  }
})

test('/btw alone opens the panel with nothing to send', async () => {
  const r = setup()
  r.input.value = '/btw  '
  r.s.askFromSlash(r.input.value)
  await settle()
  assert.deepEqual([r.input.value, r.asked], ['', ['']])
})

test('not usable here: a toast, the draft kept, nothing asked', async () => {
  const cases = [
    [{ popout: true }, 'run.sideChat.errors.popout'],
    [{ bound: false }, 'run.sideChat.errors.popout'],
    [{ run: { status: 'done', engine: 'shell' } }, 'run.sideChat.errors.engine'],
    [{ run: { status: 'done', engine: 'claude', role: 'worker' } }, 'run.sideChat.errors.fork_worker'],
    [{ run: { status: 'fetched', engine: 'codex' } }, 'run.sideChat.errors.not_started'],
    [{ run: null }, 'run.sideChat.errors.not_started'],
  ]
  for (const [opts, key] of cases) {
    const r = setup(opts)
    r.input.value = '/btw q'
    r.s.askFromSlash(r.input.value)
    await settle()
    assert.deepEqual([r.errors, r.input.value, r.asked], [[key], '/btw q', []], key)
  }
})

test('a question that did not go out comes back only into an empty composer of the same session', async () => {
  const back = setup({ answer: false })
  back.s.askFromSlash('/btw q')
  await settle()
  assert.equal(back.input.value, '/btw q')
  const typed = setup({ answer: false })
  typed.s.askFromSlash('/btw q')
  typed.input.value = 'new draft'
  await settle()
  assert.equal(typed.input.value, 'new draft')
  const switched = setup({ answer: false })
  switched.s.askFromSlash('/btw q')
  switched.core.currentRunId.value = 'run-2'
  await settle()
  assert.equal(switched.input.value, '')
  const empty = setup({ answer: false })
  empty.s.askFromSlash('/btw')
  await settle()
  assert.equal(empty.input.value, '')
})
