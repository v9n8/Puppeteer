// Settings screens show a translated "what failed" line for an error and keep the
// error as the toast's detail line (toastError with `summary`), instead of the
// raw text alone. Mostly static: the repo has no component-mount tests.
// Run: node --test src/lib/__tests__/settingsErrorToasts.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { errorText } from '../featureGate.ts'

const USE = 'const { toastError } = useFeatureErrorToast()'

// file → [[i18n key, how many call sites name it], …]
const SITES = {
  'components/SettingsBackup.vue': [
    ['settings.backup.exportFailed', 1],
    ['settings.backup.readFailed', 1],
    ['settings.backup.importFailed', 1],
  ],
  'components/settings/NotificationPauseRow.vue': [['tray.pause.failed', 1]],
  'components/settings/EngineAccountsCard.vue': [
    ['settings.accounts.setDefaultFailed', 3],
    ['settings.accounts.deleteFailed', 1],
  ],
  'components/settings/AwsAccountsSettings.vue': [['settings.accounts.deleteFailed', 1]],
  'components/settings/GitlabAccountsSettings.vue': [['settings.accounts.deleteFailed', 1]],
  'components/settings/GithubAccountsSettings.vue': [['settings.accounts.deleteFailed', 1]],
  'components/settings/FlagsSettings.vue': [
    ['sessionFlags.settings.reorderFailed', 1],
    ['sessionFlags.settings.colorFailed', 1],
    ['sessionFlags.settings.deleteFailed', 1],
    ['sessionFlags.settings.restoreFailed', 1],
  ],
  // call() passes its summary through; each command names its own failure.
  'components/settings/AutoBackupSettings.vue': [
    ['autoBackup.saveFailed', 1],
    ['autoBackup.runFailed', 1],
    ['autoBackup.loadFailed', 1],
    ['autoBackup.openFolderFailed', 1],
  ],
  'components/settings/McpSettings.vue': [
    ['mcp.list.toast.importFailed', 1],
    ['mcp.list.toast.exportFailed', 1],
    ['mcp.list.toast.deleteFailed', 1],
    ['mcp.list.toast.toggleFailed', 1],
    ['mcp.list.toast.addFailed', 1],
  ],
  'components/settings/AboutSettings.vue': [['about.autoUpdateFailed', 1]],
  'components/settings/ResponseStylesSettings.vue': [
    ['responseStyles.loadFailed', 1],
    ['responseStyles.deleteFailed', 1],
    ['responseStyles.restoreFailed', 1],
  ],
  'components/settings/GeneralSettings.vue': [['settings.general.launchAtLoginFailed', 1]],
  'components/settings/MemorySettings.vue': [
    ['memory.saveFailed', 1],
    ['memory.overwriteFailed', 1],
  ],
  'components/AzureAccountsSettings.vue': [['settings.accounts.deleteFailed', 1]],
  'components/FeaturesSettings.vue': [
    ['features.settings.saveFailed', 1],
    ['features.settings.resetFailed', 1],
  ],
  'components/InboxApiSettings.vue': [['settings.inboxApi.regenerateFailed', 1]],
}

const read = (rel) => readFileSync(new URL(`../../${rel}`, import.meta.url), 'utf8')
const count = (src, s) => src.split(s).length - 1

function message(lang, key) {
  const [ns, ...path] = key.split('.')
  let node = JSON.parse(read(`i18n/locales/${lang}/${ns}.json`))
  for (const part of path) node = node?.[part]
  return node
}

for (const [rel, sites] of Object.entries(SITES)) {
  test(`${rel}: errors show a translated summary with the raw error as detail`, () => {
    const src = read(rel)
    assert.equal(count(src, 'toast.error(String(e'), 0, 'raw error toast left')
    // At column 0 of <script setup>, not inside a handler.
    assert.ok(src.includes(`\n${USE}\n`), 'useFeatureErrorToast() is called in setup')
    for (const [key, n] of sites) assert.equal(count(src, `t('${key}')`), n, key)
  })
}

test('every new key has a non-empty en and vi message', () => {
  const keys = new Set(Object.values(SITES).flatMap((sites) => sites.map(([key]) => key)))
  for (const key of keys) {
    for (const lang of ['en', 'vi']) {
      const text = message(lang, key)
      assert.equal(typeof text, 'string', `${lang}: ${key}`)
      assert.ok(text.trim(), `${lang}: ${key} is empty`)
    }
  }
})

test('the translated messages that existed before stay', () => {
  const auto = read('components/settings/AutoBackupSettings.vue')
  assert.ok(auto.includes("toast.error(t('autoBackup.alreadyRunning'))"))
  const memory = read('components/settings/MemorySettings.vue')
  assert.ok(memory.includes('if (isMemoryConflict(e)) conflict.value = true'))
})

test('ResponseStylesSettings gets toastError before its immediate watch runs', () => {
  const src = read('components/settings/ResponseStylesSettings.vue')
  const use = src.indexOf(USE)
  assert.ok(use > 0 && use < src.indexOf('watch('))
})

test('toastError puts the error in the detail line when a summary is given', () => {
  const src = read('composables/useFeatureErrorToast.ts')
  assert.ok(src.includes('toast.error(opts.summary, opts.duration, undefined, errorText(err, t))'))
})

test('the detail line of a database_busy error is the translated reason, not the raw text', () => {
  const en = JSON.parse(read('i18n/locales/en/features.json'))
  const t = (key) => key.split('.').slice(1).reduce((o, k) => o[k], en)
  assert.equal(
    errorText('database_busy: pool timed out while waiting for an open connection', t),
    'The database is busy. Try again in a few seconds.',
  )
  assert.equal(errorText('Permission denied (os error 13)', t), 'Permission denied (os error 13)')
})
