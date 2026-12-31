// Source-level checks that an error the UI used to swallow (`openUrl(..).catch(() => {})`)
// now reaches puppeteer.log through `logIgnored` and shows the "couldn't open the link"
// toast. Reads the sources because globalErrors.ts imports `@/lib/tauri`, which Node
// cannot load.
// Run: node --test src/lib/__tests__/ignoredErrors.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(`../../${p}`, import.meta.url), 'utf8')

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

test('App.vue routes both Help links through openLink with a context label', () => {
  const src = read('App.vue')
  assert.match(src, /openLink\(DOCS_URL, 'help\.docs'\)/)
  assert.match(src, /openLink\(NEW_ISSUE_URL, 'help\.reportIssue'\)/)
})

test('AboutSettings.vue repo button calls openRepo', () => {
  assert.match(read('components/settings/AboutSettings.vue'), /@click="openRepo"/)
})
