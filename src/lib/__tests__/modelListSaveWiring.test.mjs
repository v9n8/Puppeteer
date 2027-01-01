// Settings › Model and Project › Model save a list built from one account's view: both
// pass the ids other scanned accounts list, so a model only another account offers keeps
// its saved state. Source checks; the merge itself is tested in enabledModels.test.mjs.
// Run: node --test src/lib/__tests__/modelListSaveWiring.test.mjs
import test from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'

const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8')
const SETTINGS = read('../../components/settings/ModelSettings.vue')
const PROJECT = read('../../components/projects/ProjectModels.vue')

test('Settings › Model keeps the ids the shown source does not list', () => {
  assert.match(SETTINGS, /engineListToSave\(ids\(e\), saved\.value\[e\], flippedIn\(e\), otherScannedIds\(modelCatalog\.state, e, ids\(e\)\)\)/)
})

test('Project › Model keeps locked ids and other accounts\' ids, excluding every row', () => {
  for (const e of ['claude', 'codex']) {
    assert.match(PROJECT, new RegExp(`engineListToSave\\(ids\\('${e}'\\), base\\.value\\.${e}, flippedIn\\('${e}'\\), unshown\\('${e}'\\)\\)`))
  }
  assert.match(PROJECT, /const unshown = \(e: ModelEngine\) => \[\.\.\.lockedIds\(e\), \.\.\.otherScannedIds\(modelCatalog\.state, e, available\.value\[e\]\.map\(\(m\) => m\.id\)\)\]/)
})

test('the store builds its state with catalogStateOf, so known ids stay beside the catalog', () => {
  const STORE = read('../../stores/modelCatalog.ts')
  assert.match(STORE, /state\.value = catalogStateOf\(caches\)/)
  assert.doesNotMatch(STORE, /interface ModelCaches/)
})
