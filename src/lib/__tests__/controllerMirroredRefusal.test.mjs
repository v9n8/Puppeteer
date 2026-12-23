// The phone's notice when the Host refuses a prompt for a session synced from
// the CLI: the app never writes into such a session, so the phone tells the user
// to fork it on the desktop instead of showing the raw refusal code.
// Run: node --test src/lib/__tests__/controllerMirroredRefusal.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (path) => readFileSync(new URL(`../../../${path}`, import.meta.url), 'utf8')

test('a refusal for a synced session shows its own message', () => {
  const app = read('src/controller/App.vue')
  const notice = app.slice(app.indexOf('function hostRejectedNotice('))
  const body = notice.slice(0, notice.indexOf('\n}\n'))
  const mapped = body.indexOf("if (reason === 'mirrored_fork_required') return t('controller.app.mirroredForkRequired')")
  assert.ok(mapped > 0, 'hostRejectedNotice maps mirrored_fork_required')
  assert.ok(mapped < body.indexOf("t('controller.app.hostRejectedReason'"), 'before the generic reason')
})

test('the synced-session message exists in every UI language', () => {
  for (const lang of ['en', 'vi']) {
    const app = JSON.parse(read(`src/i18n/locales/${lang}/controller.json`)).app
    assert.equal(typeof app.mirroredForkRequired, 'string', lang)
    assert.ok(app.mirroredForkRequired.trim().length > 0, lang)
    assert.match(app.mirroredForkRequired, /fork/i, lang)
  }
})
