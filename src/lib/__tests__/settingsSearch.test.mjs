// Unit tests for lib/settingsSearch.ts + lib/settingsSearchRows.ts (the Settings search).
// Run: node --test src/lib/__tests__/settingsSearch.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { SETTINGS_SECTIONS } from '../settingsSections.ts'
import { SETTINGS_SEARCH_ROWS } from '../settingsSearchRows.ts'
import {
  MAX_SEARCH_RESULTS, TAB_LABEL_KEY, isEntryOff, resultPath, searchSettings, searchTarget, settingsSearchIndex,
} from '../settingsSearch.ts'

const LOCALES = new URL('../../i18n/locales/', import.meta.url)
const messages = {}
for (const lang of ['en', 'vi']) {
  messages[lang] = {}
  for (const f of readdirSync(new URL(`${lang}/`, LOCALES))) {
    messages[lang][f.replace(/\.json$/, '')] = JSON.parse(readFileSync(new URL(`${lang}/${f}`, LOCALES), 'utf8'))
  }
}
/** The message of a full key (`<file>.<path…>`), or undefined. */
const lookup = (lang, key) => {
  const [ns, ...path] = key.split('.')
  return path.reduce((o, k) => (o && typeof o === 'object' ? o[k] : undefined), messages[lang][ns])
}
const tFor = (lang) => (key) => lookup(lang, key) ?? key
const t = tFor('vi')
const tEn = tFor('en')
const index = settingsSearchIndex(SETTINGS_SECTIONS, SETTINGS_SEARCH_ROWS, t, tEn)
const prop = (id, effective) => ({
  id, stored: null, effective, locked: false, default: effective, degraded: [], reason_key: null,
})
const treeAll = (on) => [
  { module: 'app', enabled: true, locked: false, props: [prop('app.command_palette', on)] },
  { module: 'infra_access', enabled: on, locked: false, props: [prop('infra_access.aws', on), prop('infra_access.azure', on)] },
  { module: 'integrations', enabled: on, locked: false, props: [prop('integrations.google', on)] },
  { module: 'productivity', enabled: on, locked: false, props: [prop('productivity.notes', on)] },
]
const find = (q, tree = treeAll(true)) => searchSettings(index, q, tree)
const ids = (list) => list.map((e) => e.id)

// ── Search behaviour ────────────────────────────────────────────────────────

test('"font" finds the font rows of General', () => {
  const hit = find('font')
  assert.ok(hit.length > 0)
  assert.ok(ids(hit).includes('general-font'))
  assert.ok(hit.filter((e) => e.section === 'general').length >= 4)
})

test('accents are ignored: "phong nen" / "phong chu" match Vietnamese labels and keywords', () => {
  assert.ok(find('phong chu').length > 0)
  assert.ok(ids(find('phim tat')).includes('shortcuts-keymap'))
})

test('English labels match while the app is in Vietnamese', () => {
  assert.ok(ids(find('color theme')).includes('general-colorTheme'))
})

test('every word must be present, any order; case is ignored', () => {
  assert.ok(ids(find('THEME color')).includes('general-colorTheme'))
  assert.deepEqual(find('font zzzzqq'), [])
})

test('empty query and no match give nothing', () => {
  assert.deepEqual(find(''), [])
  assert.deepEqual(find('   '), [])
  assert.deepEqual(find('xyz'), [])
})

test('a row name ranks before a keyword-only match, results are capped', () => {
  const hit = find('model')
  assert.ok(hit.length <= MAX_SEARCH_RESULTS)
  const firstKeywordOnly = hit.findIndex((e) => !e.labelFolded.includes('model'))
  const lastNameMatch = hit.map((e) => e.labelFolded.includes('model')).lastIndexOf(true)
  if (firstKeywordOnly !== -1) assert.ok(lastNameMatch < firstKeywordOnly)
})

test('a section switched off by its prop stays listed, marked off, in the same order (Shortcuts)', () => {
  const off = treeAll(false)
  const on = treeAll(true)
  const hitOff = find('phim', off)
  assert.ok(hitOff.some((e) => e.section === 'shortcuts'))
  for (const e of hitOff.filter((x) => x.section === 'shortcuts')) assert.ok(isEntryOff(e, off), e.id)
  for (const e of find('phim', on)) assert.ok(!isEntryOff(e, on), e.id)
  assert.deepEqual(ids(hitOff), ids(find('phim', on)))
})

test('before the tree loads, sections switched off are left out and nothing reads as off', () => {
  assert.ok(!find('phim', []).some((e) => e.section === 'shortcuts'))
  for (const e of find('font', [])) assert.ok(!isEntryOff(e, []), e.id)
})

test('the reminder lead is not in Settings search (it lives in the Notes screen)', () => {
  for (const q of ['nhac truoc han', 'remind before deadline']) {
    const hit = find(q)
    assert.ok(!hit.some((e) => e.section === 'notes'), q)
    assert.ok(!ids(hit).includes('notes-reminderLead'), q)
  }
})

test('resultPath: Group › Section, plus the tab of a row inside a tab', () => {
  const quota = index.find((e) => e.id === 'limits-block5h')
  assert.equal(resultPath(quota, t), `${t('settings.groups.ai')} › ${t('settings.sections.limits')} › ${t('settings.sessions.quotaTitle')}`)
  const font = index.find((e) => e.id === 'general-font')
  assert.equal(resultPath(font, t).split(' › ').length, 2)
})

test('routing rows open the tab that holds them', () => {
  const tabs = Object.fromEntries(SETTINGS_SEARCH_ROWS.routing.map((r) => [r.id, r.tab]))
  assert.deepEqual(tabs, {
    'routing-policy': 'config',
    'routing-escalation': 'config',
    'routing-autoUpdate': 'config',
    'routing-table': 'config',
    'routing-report': 'report',
    'routing-updateNow': 'history',
  })
  const report = index.find((e) => e.id === 'routing-report')
  assert.equal(resultPath(report, t), `${t('settings.groups.ai')} › ${t('settings.sections.routing')} › ${t('routing.tabs.report')}`)
})

test('searching a routing row finds it with its tab, in vi and en', () => {
  const cases = [
    ['Bảng định tuyến', 'routing-table', 'config'],
    ['Routing table', 'routing-table', 'config'],
    ['Báo cáo định tuyến', 'routing-report', 'report'],
    ['Cập nhật ngay', 'routing-updateNow', 'history'],
    ['Update now', 'routing-updateNow', 'history'],
  ]
  for (const [q, id, tab] of cases) {
    const hit = find(q).find((e) => e.id === id)
    assert.ok(hit, `${q}: ${id} not found`)
    assert.equal(hit.tab, tab, q)
  }
})

test('search terms of the acceptance list all find something', () => {
  const words = [
    'font', 'theme', 'phím', 'shortcut', 'ghim', 'MCP', 'flag', 'model', 'quota', 'giới hạn', 'relay',
    'xác thực tất cả', 'phiên bản', 'version', 'cập nhật', 'có gì mới', 'sao lưu', 'backup', 'memory', 'dịch',
  ]
  // With Remote offered by the tree: its Relay rows are hidden otherwise (see the end of this file).
  const tree = [...treeAll(true), { module: 'remote', enabled: true, locked: false, unavailable: false, props: [] }]
  const idx = settingsSearchIndex(SETTINGS_SECTIONS, SETTINGS_SEARCH_ROWS, t, tEn, tree)
  for (const w of words) assert.ok(searchSettings(idx, w, tree).length > 0, `no result for "${w}"`)
})

// ── The index is complete and true ──────────────────────────────────────────

test('every section is found by its own name, and has at least one declared row', () => {
  for (const s of SETTINGS_SECTIONS) {
    assert.ok(index.some((e) => e.isSection && e.section === s.id), `${s.id}: no entry by name`)
    assert.ok((SETTINGS_SEARCH_ROWS[s.id] ?? []).length >= 1, `${s.id}: no row declared`)
    assert.ok(find(t(s.labelKey)).some((e) => e.section === s.id), `${s.id}: not found by "${t(s.labelKey)}"`)
  }
})

test('no unknown section in the rows, and row ids are unique', () => {
  const known = new Set(SETTINGS_SECTIONS.map((s) => s.id))
  for (const k of Object.keys(SETTINGS_SEARCH_ROWS)) assert.ok(known.has(k), `rows for unknown section ${k}`)
  const all = Object.values(SETTINGS_SEARCH_ROWS).flat().map((r) => r.id)
  assert.equal(new Set(all).size, all.length, 'duplicate row id')
})

test('every labelKey / keywordsKey / tab label exists in en and vi', () => {
  const keys = new Set(SETTINGS_SECTIONS.map((s) => s.labelKey))
  for (const g of ['general', 'ai', 'connections', 'system']) keys.add(`settings.groups.${g}`)
  for (const r of Object.values(SETTINGS_SEARCH_ROWS).flat()) {
    keys.add(r.labelKey)
    if (r.keywordsKey) keys.add(r.keywordsKey)
  }
  for (const tabs of Object.values(TAB_LABEL_KEY)) for (const k of Object.values(tabs)) keys.add(k)
  for (const k of ['placeholder', 'label', 'count', 'footer', 'none', 'noneHint', 'clear', 'off']) keys.add(`settings.search.${k}`)
  for (const lang of ['en', 'vi']) {
    for (const k of keys) assert.equal(typeof lookup(lang, k), 'string', `${lang}: missing ${k}`)
  }
})

test('a row inside a tab names a tab its section really has', () => {
  for (const [section, rows] of Object.entries(SETTINGS_SEARCH_ROWS)) {
    for (const r of rows.filter((x) => x.tab)) {
      assert.ok(TAB_LABEL_KEY[section]?.[r.tab], `${r.id}: tab ${r.tab} is not declared for ${section}`)
    }
  }
})

function vueFiles(dir) {
  const out = []
  for (const name of readdirSync(dir)) {
    const p = join(dir, name)
    if (statSync(p).isDirectory()) out.push(...vueFiles(p))
    else if (name.endsWith('.vue')) out.push(p)
  }
  return out
}

test('every row id is carried by a screen (no ghost rows)', () => {
  const sources = vueFiles(new URL('../../', import.meta.url).pathname)
    .map((p) => readFileSync(p, 'utf8'))
    .filter((s) => /settings-id|search-id/.test(s))
  for (const r of Object.values(SETTINGS_SEARCH_ROWS).flat()) {
    const direct = new RegExp(`(data-settings-id|search-id)="${r.id}"`)
    const quoted = new RegExp(`['"]${r.id}['"]`)
    assert.ok(sources.some((s) => direct.test(s) || (/data-settings-id/.test(s) && quoted.test(s))), `${r.id}: no data-settings-id / search-id in any .vue`)
  }
})

// ── Feature switches and entries that are off ───────────────────────────────

/** `app` (palette on), `infra_access` (AWS + Azure), `integrations` (google), `library` with its hidden prop. */
const treeCloud = (moduleOn, cloudOn) => [
  { module: 'app', enabled: true, locked: false, props: [prop('app.command_palette', true)] },
  {
    module: 'infra_access', enabled: moduleOn, locked: false,
    props: ['aws', 'azure'].map((c) => prop(`infra_access.${c}`, moduleOn && cloudOn)),
  },
  { module: 'integrations', enabled: true, locked: false, props: [prop('integrations.google', true)] },
  { module: 'library', enabled: true, locked: false, props: [prop('library.groups', true)] },
]
const idxFor = (tree) => settingsSearchIndex(SETTINGS_SECTIONS, SETTINGS_SEARCH_ROWS, t, tEn, tree)
const entry = (tree, id) => idxFor(tree).find((e) => e.id === id)

test('every module and visible switch is a result, under General › Features › <module>', () => {
  const tree = treeCloud(true, true)
  const idx = idxFor(tree)
  const azure = idx.find((e) => e.id === 'feature:infra_access.azure')
  assert.ok(idx.some((e) => e.id === 'feature:infra_access'))
  assert.ok(idx.some((e) => e.id === 'feature:app.command_palette'))
  assert.ok(!idx.some((e) => e.id === 'feature:library.groups'), 'hidden prop is not searchable')
  assert.equal(azure.label, t('features.prop.infra_access.azure'))
  assert.equal(azure.section, 'features')
  const path = `${t('settings.groups.general')} › ${t('settings.sections.features')} › ${t('features.module.infra_access')}`
  assert.equal(resultPath(azure, t), path)
  assert.equal(resultPath(idx.find((e) => e.id === 'feature:infra_access'), t), path)
  for (const q of ['aws', 'azure']) {
    assert.ok(ids(searchSettings(idx, q, tree)).includes(`feature:infra_access.${q}`), q)
  }
  // The English module name finds it while the app is in Vietnamese.
  assert.ok(ids(searchSettings(idx, 'integrations', tree)).includes('feature:integrations'))
  for (const e of idx.filter((x) => x.switchId)) {
    for (const lang of ['en', 'vi']) {
      assert.equal(typeof lookup(lang, `features.${e.switchId.includes('.') ? 'prop' : 'module'}.${e.switchId}`), 'string', `${lang}: ${e.id}`)
    }
  }
})

test('the module name lists its switches after the ones named by the query', () => {
  const tree = treeCloud(true, true)
  const hit = searchSettings(idxFor(tree), t('features.module.infra_access'), tree)
  assert.ok(ids(hit).includes('feature:infra_access.azure'))
})

test('a section or row that is off opens Features on its switches, never itself', () => {
  const paletteOff = [{ module: 'app', enabled: true, locked: false, props: [prop('app.command_palette', false)] }]
  for (const id of ['section:shortcuts', 'shortcuts-palette']) {
    const e = entry(paletteOff, id)
    assert.ok(e, id)
    assert.ok(isEntryOff(e, paletteOff), id)
    assert.deepEqual(searchTarget(e, paletteOff), { kind: 'features', ids: ['app.command_palette'] }, id)
    const moduleOff = [{ module: 'app', enabled: false, locked: false, props: [prop('app.command_palette', false)] }]
    assert.deepEqual(searchTarget(e, moduleOff), { kind: 'features', ids: ['app'] }, id)
  }
  assert.ok(ids(searchSettings(idxFor(paletteOff), 'phim', paletteOff)).includes('section:shortcuts'))
  const on = treeCloud(true, true)
  assert.deepEqual(searchTarget(entry(on, 'section:shortcuts'), on), { kind: 'place' })
  assert.deepEqual(searchTarget(entry(on, 'general-font'), on), { kind: 'place' })
})

test('a switch result opens that switch, its module first when the module is off', () => {
  const id = 'feature:infra_access.azure'
  const cloudOff = treeCloud(true, false)
  assert.ok(isEntryOff(entry(cloudOff, id), cloudOff))
  assert.deepEqual(searchTarget(entry(cloudOff, id), cloudOff), { kind: 'features', ids: ['infra_access.azure'] })
  const moduleOff = treeCloud(false, false)
  assert.deepEqual(searchTarget(entry(moduleOff, id), moduleOff), { kind: 'features', ids: ['infra_access', 'infra_access.azure'] })
  assert.deepEqual(searchTarget(entry(moduleOff, 'feature:infra_access'), moduleOff), { kind: 'features', ids: ['infra_access'] })
  const on = treeCloud(true, true)
  assert.ok(!isEntryOff(entry(on, id), on))
  assert.deepEqual(searchTarget(entry(on, id), on), { kind: 'features', ids: ['infra_access.azure'] })
})

test('with every switch on, old queries give the old results plus switch results', () => {
  const on = treeCloud(true, true)
  const idx = idxFor(on)
  const words = [
    'font', 'theme', 'phím', 'shortcut', 'ghim', 'MCP', 'flag', 'model', 'quota', 'giới hạn', 'relay',
    'xác thực tất cả', 'phiên bản', 'version', 'cập nhật', 'có gì mới', 'sao lưu', 'backup', 'memory', 'dịch',
    'tính năng', 'features',
  ]
  for (const q of words) {
    const old = searchSettings(index, q, on)
    const neu = searchSettings(idx, q, on).filter((e) => !e.switchId)
    assert.deepEqual(ids(neu), ids(old).slice(0, neu.length), q)
  }
  for (const q of ['tính năng', 'features']) {
    assert.deepEqual(ids(searchSettings(idx, q, on)), ids(searchSettings(index, q, on)), q)
  }
})

test('the switch index still caps results', () => {
  const on = treeCloud(true, true)
  assert.ok(searchSettings(idxFor(on), 'a', on).length <= MAX_SEARCH_RESULTS)
})

// ── A module locked off for this release ────────────────────────────────────

const RELAY_ROWS = [
  'devices-relayUrl', 'devices-authToken', 'devices-deviceName', 'devices-masterPassword',
  'devices-legacyLoginSalt', 'devices-remoteKeepAwake', 'devices-checkRelay',
]
// Module `remote` as the backend sends it: a locked module marks its props locked too.
const remoteTree = (unavailable, on = !unavailable) => [
  ...treeAll(true),
  {
    module: 'remote', enabled: on, locked: false, unavailable,
    props: [{ ...prop('remote.remote_control', on), unavailable }],
  },
]

test('Remote locked off: no Remote control section, no Relay rows; Backup stays in its own section', () => {
  const tree = remoteTree(true)
  const off = ids(idxFor(tree))
  for (const id of RELAY_ROWS) assert.ok(!off.includes(id), `${id} still listed`)
  assert.ok(!off.includes('section:devices'), 'a locked section would lead nowhere')
  assert.ok(off.includes('section:backup'))
  assert.equal(idxFor(tree).find((e) => e.id === 'devices-backup')?.section, 'backup')
  const hits = searchSettings(idxFor(tree), 'relay', tree)
  assert.ok(!hits.some((e) => e.section === 'devices' || RELAY_ROWS.includes(e.id)), ids(hits).join(', '))
  assert.ok(ids(searchSettings(idxFor(tree), 'backup', tree)).includes('devices-backup'))

  const on = ids(idxFor(remoteTree(false)))
  for (const id of RELAY_ROWS) assert.ok(on.includes(id), `${id} missing while Remote is available`)
  // Fails closed: before the tree loads (or when it failed to), the Remote page shows no Relay card.
  for (const id of RELAY_ROWS) assert.ok(!ids(index).includes(id), `${id} listed before the tree loads`)
  for (const id of RELAY_ROWS) assert.ok(!ids(idxFor(treeAll(true))).includes(id), `${id} listed with no remote module in the tree`)
})

test('Remote switched off: its entries are marked off and open Features, never the hidden section', () => {
  const tree = remoteTree(false, false)
  const hits = searchSettings(idxFor(tree), 'relay', tree)
  const relay = hits.filter((e) => e.section === 'devices')
  assert.ok(relay.length > 0, ids(hits).join(', '))
  for (const e of relay) {
    assert.equal(isEntryOff(e, tree), true, e.id)
    assert.equal(searchTarget(e, tree).kind, 'features', e.id)
  }
  const backup = searchSettings(idxFor(tree), 'backup', tree).find((e) => e.id === 'devices-backup')
  assert.equal(backup?.section, 'backup')
  assert.equal(isEntryOff(backup, tree), false)
  assert.equal(searchTarget(backup, tree).kind, 'place')
})

test('Remote switched on: its entries open their own section', () => {
  const tree = remoteTree(false, true)
  const relay = searchSettings(idxFor(tree), 'relay', tree).filter((e) => e.section === 'devices')
  assert.ok(relay.length > 0)
  for (const e of relay) assert.equal(searchTarget(e, tree).kind, 'place', e.id)
  assert.ok(ids(searchSettings(idxFor(tree), 'backup', tree)).includes('devices-backup'))
})

test('a row module names a module of the backend registry', () => {
  const src = readFileSync(new URL('../../../src-tauri/src/features/mod.rs', import.meta.url), 'utf8')
  const registry = src.split('pub static MODULES')[1].split('\n];')[0]
  const modules = new Set([...registry.matchAll(/Module \{\s*(?:\/\/[^\n]*\s*)*id: "(\w+)"/g)].map((m) => m[1]))
  assert.ok(modules.has('remote') && modules.has('productivity'), 'registry parsed')
  const rows = Object.values(SETTINGS_SEARCH_ROWS).flat().filter((r) => r.module)
  assert.deepEqual(rows.map((r) => r.id).sort(), [...RELAY_ROWS].sort())
  for (const r of rows) assert.ok(modules.has(r.module), `${r.id}: unknown module ${r.module}`)
})
