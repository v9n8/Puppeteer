// Source-level checks that an error the UI used to swallow (`openUrl(..).catch(() => {})`)
// now reaches puppeteer.log through `logIgnored` and shows the "couldn't open the link"
// toast, and that no router push / replace swallows its error (logNavError). Reads the
// sources because globalErrors.ts imports `@/lib/tauri`, which Node cannot load.
// Run: node --test src/lib/__tests__/ignoredErrors.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8')

/** `src/**` .ts / .vue files, relative to src/, without tests and the frozen controller. */
function sources(dir = '') {
  return readdirSync(new URL(`../../${dir}`, import.meta.url), { withFileTypes: true }).flatMap((e) => {
    const rel = `${dir}${e.name}`
    if (e.isDirectory()) return e.name === '__tests__' || rel === 'controller' ? [] : sources(`${rel}/`)
    return /\.(ts|vue)$/.test(e.name) ? [rel] : []
  })
}

const SWALLOW = /\.catch\(\s*\(\s*\)\s*=>\s*(\{\s*\}|undefined|null|true)\s*\)/g

/** Lines of `router.push(..)` / `router.replace(..)` (chained, multi-line or in a ternary) followed by an empty catch. */
function navSwallows(src) {
  const lines = []
  for (const m of src.matchAll(SWALLOW)) {
    let k = m.index - 1
    while (k >= 0 && /\s/.test(src[k])) k--
    if (src[k] !== ')') continue
    let depth = 0
    let j = k
    for (; j >= 0; j--) {
      if (src[j] === ')') depth++
      else if (src[j] === '(' && --depth === 0) break
    }
    const head = src.slice(Math.max(0, j - 60), j)
    const group = src.slice(j, k + 1)
    const direct = /router\s*\.\s*(push|replace)\s*$/.test(head)
    const ternary = /^\(\s*[\w.]+\s*\?/.test(group) && /router\s*\.\s*(push|replace)\s*\(/.test(group)
    if (direct || ternary) lines.push(src.slice(0, m.index).split('\n').length)
  }
  return lines
}

test('UiErrorSource has the ignored source', () => {
  assert.match(read('lib/uiErrorLog.ts'), /export type UiErrorSource = [^\n]*'ignored'/)
})

test('logIgnored reports with the ignored source and the context as info', () => {
  assert.match(
    read('lib/globalErrors.ts'),
    /export function logIgnored\(context: string, err: unknown\): void \{\s*reportUiError\('ignored', err, \{ info: context \}\)/,
  )
})

for (const file of ['App.vue', 'components/UpdateDialog.vue', 'components/settings/AboutSettings.vue', 'components/remote/RemoteIntro.vue']) {
  test(`${file}: openUrl failures are logged and toasted, not swallowed`, () => {
    const src = read(file)
    assert.doesNotMatch(src, /openUrl\([^)]*\)\.catch\(\(\) => \{\}\)/)
    assert.match(src, /import \{[^}]*\blogIgnored\b[^}]*\} from '@\/lib\/globalErrors'/)
    assert.match(src, /logIgnored\(/)
    assert.match(src, /toastError\(err, \{ summary: t\('common\.openLinkFailed'\) \}\)/)
  })
}

test('logNavError skips navigation failures and router errors, logs the rest through logIgnored', () => {
  assert.match(
    read('lib/globalErrors.ts'),
    /export function logNavError\(context: string, err: unknown\): void \{\s*if \(isNavigationFailure\(err\) \|\| reportedByRouter\(err\)\) return\s*logIgnored\(context, err\)/,
  )
})

test('the navigation matcher finds direct, chained, ternary and `=> true` swallows only', () => {
  const src = [
    "router.push('/a').catch(() => {})",
    'router\n  .replace({ path: x })\n  .catch(() => undefined)',
    'await (replace ? router.replace(loc) : router.push(loc)).catch(() => null)',
    "const f = await router.push({ name: 'n', params: { id } }).catch(() => true)",
    "openUrl('/x').catch(() => {})",
    "router.push('/b').catch((err) => logNavError('t.b', err))",
  ].join('\n')
  assert.deepEqual(navSwallows(src), [1, 4, 5, 6])
})

test('no router push / replace swallows its error outside the controller', () => {
  const found = sources().flatMap((f) => navSwallows(read(f)).map((line) => `src/${f}:${line}`))
  assert.deepEqual(found, [], 'use .catch((err) => logNavError(context, err))')
})

test('App.vue routes both Help links through openLink with a context label', () => {
  const src = read('App.vue')
  assert.match(src, /openLink\(DOCS_URL, 'help\.docs'\)/)
  assert.match(src, /openLink\(NEW_ISSUE_URL, 'help\.reportIssue'\)/)
})

test('AboutSettings.vue repo button calls openRepo', () => {
  assert.match(read('components/settings/AboutSettings.vue'), /@click="openRepo"/)
})
