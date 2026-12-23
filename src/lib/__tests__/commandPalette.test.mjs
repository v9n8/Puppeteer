// Unit tests for lib/commandPalette.ts (⌘K palette: stored layout, items shown,
// accent-insensitive fuzzy search). Run: node --test src/lib/__tests__/commandPalette.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import {
  PALETTE_GROUPS,
  defaultPaletteConfig,
  foldText,
  fuzzyScore,
  hideItem,
  isPaletteItemOff,
  moveGroup,
  paletteTarget,
  paletteSections,
  searchAllSection,
  parsePaletteConfig,
  resetPalettePart,
  serializePaletteConfig,
  setGroupEnabled,
  togglePinned,
  unhideItem,
  visibleItems,
} from '../commandPalette.ts'

const prop = (id, effective) => ({
  id,
  stored: null,
  effective,
  locked: false,
  default: effective,
  degraded: [],
  reason_key: null,
})

// Calendar is off; Search is on.
const tree = [
  { module: 'productivity', enabled: true, locked: false, props: [prop('productivity.calendar', false)] },
  { module: 'sessions', enabled: true, locked: false, props: [prop('sessions.cross_session_search', true)] },
]

const items = [
  { id: 'go./projects', group: 'nav', label: 'Projects' },
  { id: 'go./calendar', group: 'nav', label: 'Calendar', feature: 'productivity.calendar' },
  { id: 'go./search', group: 'nav', label: 'Search', feature: 'sessions.cross_session_search' },
  { id: 'session:r1', group: 'session', label: 'Sửa lỗi đăng nhập', detail: 'Puppeteer' },
  { id: 'project:p1', group: 'project', label: 'Puppeteer', detail: '/Users/me/Puppeteer' },
  { id: 'settings.general', group: 'settings', label: 'Cài đặt chung' },
]

const ids = (sections) => sections.map((s) => [s.id, s.items.map((i) => i.id)])

test('parsePaletteConfig: missing or malformed values give the defaults', () => {
  const defaults = defaultPaletteConfig()
  assert.deepEqual(defaults.groups.map((g) => g.id), [...PALETTE_GROUPS])
  assert.ok(defaults.groups.every((g) => g.enabled))
  for (const raw of [undefined, null, '', 'not json', '[]', '42', 'null']) {
    assert.deepEqual(parsePaletteConfig(raw), defaults, String(raw))
  }
})

test('parsePaletteConfig: keeps a stored order, drops unknown groups, appends new ones', () => {
  const config = parsePaletteConfig(JSON.stringify({
    groups: [
      { id: 'project', enabled: false },
      { id: 'nope', enabled: true },
      { id: 'nav' },
      { id: 'project', enabled: true },
      'session',
    ],
    pinned: ['go./skills', 'go./skills', '', 7, 'project:p1'],
    hidden: ['project:p1', 'session:x'],
  }))
  assert.deepEqual(config.groups, [
    { id: 'project', enabled: false },
    { id: 'nav', enabled: true },
    { id: 'session', enabled: true },
    { id: 'settings', enabled: true },
  ])
  // Deduplicated, and a hidden item is never pinned.
  assert.deepEqual(config.pinned, ['go./skills'])
  assert.deepEqual(config.hidden, ['project:p1', 'session:x'])
})

// The saved prompts group (Settings → Prompt Templates) was removed: a layout
// stored before still names it and its items.
test('parsePaletteConfig: a layout from before the prompt group was removed still works', () => {
  const config = parsePaletteConfig(JSON.stringify({
    groups: [
      { id: 'prompt', enabled: true },
      { id: 'settings', enabled: false },
      { id: 'nav', enabled: true },
      { id: 'session', enabled: true },
      { id: 'project', enabled: true },
    ],
    pinned: ['prompt:a', 'project:p1'],
    hidden: ['prompt:b', 'settings.prompts'],
  }))
  assert.deepEqual(config.groups.map((g) => g.id), ['settings', 'nav', 'session', 'project'])
  assert.equal(config.groups[0].enabled, false)
  // Stale ids are kept, so Settings → Command palette can still unpin / show them,
  // but the palette lists nothing for them.
  assert.deepEqual(config.pinned, ['prompt:a', 'project:p1'])
  assert.deepEqual(config.hidden, ['prompt:b', 'settings.prompts'])
  assert.deepEqual(ids(paletteSections(items, config, tree, '')), [
    ['pinned', ['project:p1']],
    ['nav', ['go./projects', 'go./search']],
    ['session', ['session:r1']],
  ])
  assert.deepEqual(togglePinned(config, 'prompt:a').pinned, ['project:p1'])
  assert.deepEqual(unhideItem(config, 'prompt:b').hidden, ['settings.prompts'])
})

test('serializePaletteConfig round-trips', () => {
  let config = defaultPaletteConfig()
  config = moveGroup(config, 'settings', -10)
  config = setGroupEnabled(config, 'session', false)
  config = togglePinned(config, 'go./skills')
  config = hideItem(config, 'project:p1')
  assert.deepEqual(parsePaletteConfig(serializePaletteConfig(config)), config)
})

test('moveGroup reorders and clamps; setGroupEnabled flips one group', () => {
  const start = defaultPaletteConfig()
  assert.deepEqual(moveGroup(start, 'project', -1).groups.map((g) => g.id), ['nav', 'project', 'session', 'settings'])
  assert.deepEqual(moveGroup(start, 'nav', 99).groups.map((g) => g.id), ['session', 'project', 'settings', 'nav'])
  assert.deepEqual(moveGroup(start, 'nav', -1).groups.map((g) => g.id), [...PALETTE_GROUPS])
  const off = setGroupEnabled(start, 'project', false)
  assert.deepEqual(off.groups.filter((g) => !g.enabled).map((g) => g.id), ['project'])
  assert.ok(start.groups.every((g) => g.enabled), 'not mutated')
})

test('togglePinned / hideItem / unhideItem work by id', () => {
  let config = defaultPaletteConfig()
  config = togglePinned(config, 'go./skills')
  config = togglePinned(config, 'project:p1')
  assert.deepEqual(config.pinned, ['go./skills', 'project:p1'])
  config = togglePinned(config, 'go./skills')
  assert.deepEqual(config.pinned, ['project:p1'])
  config = hideItem(config, 'project:p1')
  assert.deepEqual(config.pinned, [], 'hiding unpins')
  assert.deepEqual(config.hidden, ['project:p1'])
  assert.equal(hideItem(config, 'project:p1'), config, 'hiding twice is a no-op')
  config = unhideItem(config, 'project:p1')
  assert.deepEqual(config.hidden, [])
  assert.deepEqual(config.pinned, [], 'unhiding does not re-pin')
})

test('resetPalettePart restores one part and keeps the others', () => {
  let config = defaultPaletteConfig()
  config = moveGroup(config, 'settings', -4)
  config = setGroupEnabled(config, 'nav', false)
  config = togglePinned(config, 'go./skills')
  config = hideItem(config, 'project:p1')

  const groups = resetPalettePart(config, 'groups')
  assert.deepEqual(groups.groups, defaultPaletteConfig().groups)
  assert.deepEqual([groups.pinned, groups.hidden], [['go./skills'], ['project:p1']])

  const pinned = resetPalettePart(config, 'pinned')
  assert.deepEqual(pinned.pinned, [])
  assert.deepEqual([pinned.groups, pinned.hidden], [config.groups, config.hidden])

  const hidden = resetPalettePart(config, 'hidden')
  assert.deepEqual(hidden.hidden, [])
  assert.deepEqual([hidden.groups, hidden.pinned], [config.groups, config.pinned])
})

test('visibleItems: an item whose prop is off is gone, even pinned', () => {
  let config = togglePinned(defaultPaletteConfig(), 'go./calendar')
  config = togglePinned(config, 'go./search')
  assert.deepEqual(
    visibleItems(items, config, tree).map((i) => i.id),
    ['go./projects', 'go./search', 'session:r1', 'project:p1', 'settings.general'],
  )
  assert.deepEqual(ids(paletteSections(items, config, tree, '')).slice(0, 2), [
    ['pinned', ['go./search']],
    ['nav', ['go./projects']],
  ])
  // Unknown to the tree (feature not loaded yet): off.
  assert.deepEqual(visibleItems(items, config, []).map((i) => i.id).includes('go./search'), false)
})

test('paletteSections: pinned first, then the groups in their order; off groups and hidden items left out', () => {
  let config = defaultPaletteConfig()
  config = moveGroup(config, 'settings', -4)
  config = setGroupEnabled(config, 'session', false)
  config = hideItem(config, 'go./search')
  config = togglePinned(config, 'project:p1')
  config = togglePinned(config, 'settings.general')
  config = togglePinned(config, 'session:r1') // its group is off: not listed even pinned
  assert.deepEqual(ids(paletteSections(items, config, tree, '')), [
    ['pinned', ['project:p1', 'settings.general']],
    ['nav', ['go./projects']],
  ])
})

test('paletteSections: a query keeps the matches, best first, in every section', () => {
  const config = togglePinned(defaultPaletteConfig(), 'project:p1')
  // "puppeteer" names the project and is the session's detail.
  assert.deepEqual(ids(paletteSections(items, config, tree, 'puppeteer')), [
    ['pinned', ['project:p1']],
    ['session', ['session:r1']],
  ])
  // Accents ignored, word order free.
  assert.deepEqual(ids(paletteSections(items, config, tree, 'dang nhap sua')), [['session', ['session:r1']]])
  assert.deepEqual(ids(paletteSections(items, config, tree, 'cai dat')), [['settings', ['settings.general']]])
  assert.deepEqual(paletteSections(items, config, tree, 'zzzz'), [])
})

test('paletteSections: while searching an off item is listed and marked; the empty box leaves it out', () => {
  const config = togglePinned(defaultPaletteConfig(), 'go./calendar')
  assert.deepEqual(ids(paletteSections(items, config, tree, 'cal')), [['pinned', ['go./calendar']]])
  assert.deepEqual(ids(paletteSections(items, defaultPaletteConfig(), tree, 'cal')), [['nav', ['go./calendar']]])
  assert.equal(isPaletteItemOff(items[1], tree), true)
  assert.equal(isPaletteItemOff(items[2], tree), false)
  assert.equal(isPaletteItemOff(items[0], tree), false)
  // Empty box, even pinned: gone as before.
  assert.equal(paletteSections(items, config, tree, '').flatMap((s) => s.items).some((i) => i.id === 'go./calendar'), false)
})

test('paletteSections: on an equal score the item that is on comes first; a better off match still wins', () => {
  const local = [
    { id: 'a', group: 'nav', label: 'Lịch chạy', feature: 'productivity.calendar' },
    { id: 'b', group: 'nav', label: 'Lịch chạy' },
    { id: 'c', group: 'nav', label: 'Lần in chạy chậm' },
  ]
  assert.deepEqual(ids(paletteSections(local, defaultPaletteConfig(), tree, 'lich chay')), [['nav', ['b', 'a', 'c']]])
})

test('paletteSections: hidden items and off groups stay out while searching, feature off or not', () => {
  const hidden = hideItem(defaultPaletteConfig(), 'go./calendar')
  assert.deepEqual(paletteSections(items, hidden, tree, 'cal'), [])
  const navOff = setGroupEnabled(defaultPaletteConfig(), 'nav', false)
  assert.deepEqual(paletteSections(items, navOff, tree, 'cal'), [])
})

test('paletteSections: an empty tree (not loaded) adds no gated item while searching', () => {
  assert.deepEqual(paletteSections(items, defaultPaletteConfig(), [], 'search'), [])
  assert.equal(isPaletteItemOff(items[1], []), false)
})

test('paletteSections: with every switch on, a query lists what visibleItems allows', () => {
  const allOn = [
    { module: 'productivity', enabled: true, locked: false, props: [prop('productivity.calendar', true)] },
    { module: 'sessions', enabled: true, locked: false, props: [prop('sessions.cross_session_search', true)] },
  ]
  // The ids paletteSections gave for these queries before off items were searched.
  const before = {
    cal: [['nav', ['go./calendar']]],
    search: [['nav', ['go./search']]],
    puppeteer: [['session', ['session:r1']], ['project', ['project:p1']]],
    'cai dat': [['settings', ['settings.general']]],
    e: [['nav', ['go./search', 'go./calendar', 'go./projects']], ['session', ['session:r1']], ['project', ['project:p1']]],
  }
  for (const [q, expected] of Object.entries(before)) {
    const sections = paletteSections(items, defaultPaletteConfig(), allOn, q)
    assert.deepEqual(ids(sections), expected, q)
    assert.ok(sections.flatMap((s) => s.items).every((i) => !isPaletteItemOff(i, allOn)), q)
  }
})

test('paletteTarget: null runs the item; an off item names the switches to open instead', () => {
  assert.equal(paletteTarget(items[0], tree), null)
  assert.equal(paletteTarget(items[2], tree), null)
  assert.deepEqual(paletteTarget(items[1], tree), ['productivity.calendar'])
  assert.equal(paletteTarget(items[1], []), null)
  const moduleOff = [
    { module: 'orchestration', enabled: false, locked: false, props: [prop('orchestration.schedules', false)] },
  ]
  assert.deepEqual(paletteTarget({ id: 'go./schedules', group: 'nav', label: 'Lịch chạy', feature: 'orchestration.schedules' }, moduleOff), ['orchestration'])
  const slackOff = [
    { module: 'integrations', enabled: true, locked: false, props: [prop('integrations.a', false), prop('integrations.b', false)] },
  ]
  assert.deepEqual(
    paletteTarget({ id: 'x', group: 'nav', label: 'Slack', feature: 'integrations.b|integrations.a' }, slackOff),
    ['integrations.a', 'integrations.b'],
  )
})

test('foldText drops Vietnamese accents, đ included', () => {
  assert.equal(foldText('Cài Đặt chung'), 'cai dat chung')
  assert.equal(foldText('Sửa lỗi ở được'), 'sua loi o duoc')
  assert.equal(foldText('Tiếng Việt'), 'tieng viet')
})

test('fuzzyScore: substrings beat scattered letters; word starts and early hits rank higher', () => {
  assert.equal(fuzzyScore('', 'anything'), 0)
  assert.equal(fuzzyScore('xyz', 'Projects'), null)
  assert.equal(fuzzyScore('sproj', 'Projects'), null, 'letters out of order')
  assert.ok(fuzzyScore('nss', 'New session') !== null, 'letters in order')
  assert.ok(fuzzyScore('sess', 'New session') > fuzzyScore('nss', 'New session'))
  assert.ok(fuzzyScore('set', 'Settings') > fuzzyScore('set', 'Reset'), 'word start')
  assert.ok(fuzzyScore('cai', 'Cài đặt') > 0, 'accents ignored in the text')
  assert.ok(fuzzyScore('cài', 'Cai dat') > 0, 'and in the query')
  assert.equal(fuzzyScore('review missing', 'Review code'), null, 'every word must match')
})

test('searchAllSection: a row with the trimmed text, none when empty or Search is off', () => {
  assert.deepEqual(searchAllSection('  đăng nhập ', tree), {
    id: 'search',
    items: [{ id: 'search.all', query: 'đăng nhập' }],
  })
  assert.equal(searchAllSection('', tree), null)
  assert.equal(searchAllSection('   ', tree), null)
  const off = [{ module: 'sessions', enabled: true, locked: false, props: [prop('sessions.cross_session_search', false)] }]
  assert.equal(searchAllSection('login', off), null)
})
