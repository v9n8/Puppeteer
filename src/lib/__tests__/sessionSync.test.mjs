// UX-133: the rail's Fetch issue/PR icon became a manual Sync for sessions
// started outside the app (source-level, like reviewUiV3.test.mjs).
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const json = (p) => JSON.parse(read(p))

test('UX-133: the rail shows Sync beside New session, not the Fetch issue/PR popover', () => {
  const rail = read('../../components/sessions/RunSessionRail.vue')
  assert.doesNotMatch(rail, /fetchTriggerEl|fetchPanelEl|fetchOpen|run\.fetchIssuePr|handleFetch/)
  const toolbar = rail.slice(rail.indexOf('t(\'run.newSession\')'), rail.indexOf('<!-- Run history -->'))
  assert.match(toolbar, /v-if="canSyncSessions"/)
  assert.match(toolbar, /@click="syncSessions"/)
  assert.match(toolbar, /:disabled="syncingSessions"/)
  assert.match(toolbar, /:aria-label="t\('run\.syncSessionsTitle'\)"/)
})

test('UX-133: Sync reconciles both engines, reports errors and is hidden with both mirrors off', () => {
  const src = read('../../components/sessions/useSessionSync.ts')
  assert.match(src, /reconcileClaudeSessions\(projectId\)/)
  assert.match(src, /reconcileCodexSessions\(projectId\)/)
  // Unlike the silent run on project open, a failure reaches the user.
  assert.doesNotMatch(src, /\.catch\(\(\) => 0\)/)
  assert.match(src, /toast\.error\(s\.t\('run\.syncSessionsFailed'/)
  assert.match(src, /isOn\(CLAUDE_MIRROR\) \|\| s\.features\.isOn\(CODEX_MIRROR\)/)
  assert.match(src, /'sessions\.mirror_claude'/)
  assert.match(src, /'sessions\.mirror_codex'/)
  for (const lang of ['en', 'vi']) {
    const run = json(`../../i18n/locales/${lang}/run.json`)
    for (const k of ['syncSessionsTitle', 'syncSessionsDone', 'syncSessionsUpToDate', 'syncSessionsFailed']) {
      assert.ok(run[k], `${lang} run.${k}`)
    }
  }
})
