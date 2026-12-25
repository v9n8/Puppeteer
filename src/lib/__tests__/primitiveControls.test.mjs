import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

// Desktop views use the shared Checkbox / EmptyState primitives: a native
// checkbox renders in the browser's own colours (off-tone in dark mode), and a
// hand-copied empty state drifts (font weight, spacing) from the shared one.
const srcDir = fileURLToPath(new URL('../../', import.meta.url))
const read = (p) => readFileSync(srcDir + p, 'utf8')
const count = (s, re) => (s.match(re) ?? []).length

function sourceFiles(dir) {
  return readdirSync(srcDir + dir, { recursive: true })
    .filter((f) => /\.(vue|ts)$/.test(f))
    .map((f) => `${dir}/${f}`)
}

test('no native checkbox in src/components or src/views', () => {
  const offenders = [...sourceFiles('components'), ...sourceFiles('views')]
    .filter((f) => read(f).includes('type="checkbox"'))
  assert.deepEqual(offenders, [], `use <Checkbox> instead of a native checkbox in: ${offenders.join(', ')}`)
})

test('former native checkboxes are Checkbox primitives', () => {
  const expected = {
    'components/SettingsBackup.vue': 2,
    'components/InterruptedRunsBanner.vue': 1,
    'components/settings/BackupImportItems.vue': 1,
    'components/settings/AwsProfileImport.vue': 1,
    'components/running/RunningSessionsTab.vue': 2,
    'components/import/ConfigImportDialog.vue': 2,
    'views/SchedulesView.vue': 1,
  }
  for (const [file, n] of Object.entries(expected)) {
    assert.equal(count(read(file), /<Checkbox\b/g), n, file)
  }
})

test('Checkbox primitives keep their accessible names', () => {
  assert.match(read('components/settings/BackupImportItems.vue'), /<Checkbox\b[^>]*:label="item\.label"/)
  assert.match(read('components/settings/AwsProfileImport.vue'), /<Checkbox\b[^>]*:label="row\.name"/)
  const running = read('components/running/RunningSessionsTab.vue')
  assert.match(running, /<Checkbox\b[^>]*processes\.running\.action\.selectAll/)
  assert.match(running, /<Checkbox\b[^>]*processes\.running\.action\.selectRow/)
  const config = read('components/import/ConfigImportDialog.vue')
  assert.match(config, /<Checkbox\b[^>]*configImport\.pickAll/)
  assert.match(config, /<Checkbox\b[^>]*:label="c\.name"/)
})

test('empty states use the EmptyState primitive', () => {
  for (const file of [
    'components/running/BackgroundProcessesTab.vue',
    'components/app/AppPopoutHost.vue',
    'components/slack/SlackThreadsPane.vue',
  ]) {
    const src = read(file)
    assert.match(src, /<EmptyState\b/, file)
    assert.doesNotMatch(src, /h-12 w-12[^"]*rounded-xl[^"]*bg-muted/, file)
  }
})

test('Slack empty state keeps the load error and its Retry button', () => {
  const block = read('components/slack/SlackThreadsPane.vue').match(/<EmptyState\b[\s\S]*?<\/EmptyState>/)?.[0] ?? ''
  assert.match(block, /errorLine\(store\.viewError\)/)
  assert.match(block, /store\.reloadView\(\)/)
  assert.match(block, /slackThread\.banner\.retry/)
})

// aria-label replaces the wrapping <label> text as the name, so the extra line
// that label used to read (a risk warning, a run's time and mode) is linked as
// a description. It reaches the <button>: Checkbox keeps attribute fallthrough.
test('Checkbox lets aria-describedby fall through to its button', () => {
  assert.doesNotMatch(read('components/ui/Checkbox.vue'), /inheritAttrs/)
})

test('checkboxes keep the line their wrapping label used to read as a description', () => {
  const backup = read('components/SettingsBackup.vue')
  assert.match(backup, /<Checkbox\b[^>]*:aria-describedby="`backup-feature-risk-\$\{id\}`"/)
  assert.match(backup, /:id="`backup-feature-risk-\$\{id\}`"[^>]*>\{\{ t\(featureRiskKey\(id\)\) \}\}/)
  const banner = read('components/InterruptedRunsBanner.vue')
  assert.match(banner, /<Checkbox\b[^>]*:aria-describedby="`interrupted-meta-\$\{row\.run_id\}`"/)
  assert.match(banner, /:id="`interrupted-meta-\$\{row\.run_id\}`"[^>]*>\s*\{\{ rowMeta\(row\) \}\}/)
})
