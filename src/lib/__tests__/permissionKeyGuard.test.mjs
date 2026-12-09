// Tests for the permission prompt's key guard: keys pressed right after the prompt
// appears (or regains focus) were typed for another app and must not decide it.
// Run: node --test src/lib/__tests__/permissionKeyGuard.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

// Dynamic import so the source tests below still run (and report) when `keyGuard` is not exported yet.
const { keyGuard, KEY_GUARD_MS } = await import('../permissionKeys.ts')

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')
const prompt = read('../../components/PermissionPrompt.vue')
const script = prompt.slice(0, prompt.indexOf('</script>'))
const template = prompt.slice(prompt.indexOf('<template>'))

// Body of `function onKeydown(...) { ... }`, found by brace matching.
function onKeydownBody() {
  const start = script.indexOf('function onKeydown(')
  assert.ok(start >= 0, 'onKeydown exists')
  const open = script.indexOf('{', start)
  let depth = 0
  for (let i = open; i < script.length; i++) {
    if (script[i] === '{') depth++
    else if (script[i] === '}' && --depth === 0) return script.slice(open + 1, i)
  }
  throw new Error('unbalanced onKeydown')
}

// --- keyGuard ---------------------------------------------------------------

test('keys are blocked for 500 ms after arming, open from 500 ms on', () => {
  assert.equal(typeof keyGuard, 'function', 'keyGuard is exported')
  assert.equal(KEY_GUARD_MS, 500)
  const armedAt = 10_000
  assert.equal(keyGuard(armedAt, armedAt), 'blocked')
  assert.equal(keyGuard(armedAt + 499, armedAt), 'blocked')
  assert.equal(keyGuard(armedAt + 500, armedAt), 'open')
  assert.equal(keyGuard(armedAt + 501, armedAt), 'open')
})

test('a custom window is honoured', () => {
  assert.equal(typeof keyGuard, 'function', 'keyGuard is exported')
  assert.equal(keyGuard(1099, 1000, 100), 'blocked')
  assert.equal(keyGuard(1100, 1000, 100), 'open')
})

test('an unarmed guard never blocks', () => {
  assert.equal(typeof keyGuard, 'function', 'keyGuard is exported')
  assert.equal(keyGuard(0, Number.NEGATIVE_INFINITY), 'open')
})

// --- PermissionPrompt.vue wiring -------------------------------------------

test('onKeydown checks the guard before acting on any key', () => {
  const body = onKeydownBody()
  const guard = body.indexOf('keyGuard(')
  assert.ok(guard >= 0, 'onKeydown calls keyGuard')
  for (const call of ['preventDefault', 'emit(', 'goNext(', 'moveFocus(', 'goToStep(', 'toggleFocused(', 'isActivationTarget(']) {
    const at = body.indexOf(call)
    assert.ok(at < 0 || guard < at, `keyGuard runs before ${call}`)
  }
  // The IME check stays first and independent of the guard.
  assert.ok(body.indexOf('isComposing') < guard, 'IME check comes first')
  const line = body.slice(body.lastIndexOf('\n', guard), body.indexOf('\n', guard))
  assert.match(line, /=== 'blocked'\)\s*return\s*$/, 'a blocked key is a bare return')
  assert.doesNotMatch(line, /preventDefault/)
})

test('the guard is armed on mount, window focus, visible again and a new request', () => {
  assert.match(script, /function armKeyGuard\(\)\s*\{\s*if \(props\.autofocus\)/, 'arming is gated by autofocus')
  const mounted = script.slice(script.indexOf('onMounted('))
  assert.match(mounted.slice(0, mounted.indexOf('})')), /armKeyGuard\(\)/, 'armed on mount')
  assert.match(script, /window\.addEventListener\('focus', rearmKeyGuard\)/)
  assert.match(script, /window\.removeEventListener\('focus', rearmKeyGuard\)/)
  assert.match(script, /document\.addEventListener\('visibilitychange', (\w+)\)/)
  const handler = script.match(/document\.addEventListener\('visibilitychange', (\w+)\)/)[1]
  assert.match(script, new RegExp(`document\\.removeEventListener\\('visibilitychange', ${handler}\\)`))
  assert.match(script, /visibilityState === 'visible'/)
  assert.match(script, /onBeforeUnmount\(/)
  assert.match(script, /watch\(\s*\(\) => props\.request\.request_id,\s*rearmKeyGuard\s*\)/, 're-armed on a new request')
})

test('re-arming moves focus off a decision button so a stray Enter/Space cannot click it', () => {
  const start = script.indexOf('function rearmKeyGuard(')
  assert.ok(start >= 0, 'rearmKeyGuard exists')
  const body = script.slice(start, script.indexOf('\n}', start))
  assert.match(body, /armKeyGuard\(\)/)
  assert.match(body, /isActivationTarget\(active\)/)
  assert.match(body, /rootEl\.value\?\.focus\(\)/)
  assert.doesNotMatch(body, /preventDefault/)
  assert.match(script, /document\.visibilityState === 'visible'\)\s*rearmKeyGuard\(\)/)
})

test('mouse clicks on the buttons are not guarded', () => {
  const clicks = [...template.matchAll(/@click="([^"]*)"/g)].map((m) => m[1])
  assert.ok(clicks.length > 0)
  for (const c of clicks) assert.doesNotMatch(c, /keyGuard|armedAt/, c)
})

test('only the pop-out window renders the prompt with autofocus', () => {
  const src = fileURLToPath(new URL('../../', import.meta.url))
  const vueFiles = []
  const walk = (dir) => {
    for (const name of readdirSync(dir)) {
      const p = join(dir, name)
      if (statSync(p).isDirectory()) walk(p)
      else if (name.endsWith('.vue')) vueFiles.push(p)
    }
  }
  walk(src)
  const usages = []
  for (const f of vueFiles) {
    const text = readFileSync(f, 'utf8')
    for (const m of text.matchAll(/<PermissionPrompt\b[^>]*>/g)) usages.push({ file: f.slice(src.length), tag: m[0] })
  }
  assert.deepEqual(usages.map((u) => u.file).sort(), ['components/permission/InlinePermissionBlock.vue', 'views/PermissionWindow.vue'])
  for (const u of usages) {
    if (u.file === 'views/PermissionWindow.vue') assert.doesNotMatch(u.tag, /autofocus/, 'window keeps the default autofocus')
    else assert.match(u.tag, /:autofocus="false"/, `${u.file} turns autofocus off`)
  }
})
