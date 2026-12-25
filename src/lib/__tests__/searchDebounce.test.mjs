// Unit tests for lib/searchDebounce.ts (when typed search text is applied) and
// composables/useDebouncedSearch.ts (1 s after the last key, at once on Enter or an
// emptied box), plus static wiring checks of the data searches that use it.
// Run: node --test src/lib/__tests__/searchDebounce.test.mjs
import { test, mock } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'
import { readFileSync } from 'node:fs'

const libUrl = new URL('../searchDebounce.ts', import.meta.url).href
register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        if (spec === '@/lib/searchDebounce') return { url: ${JSON.stringify(libUrl)}, shortCircuit: true }
        return next(spec, ctx)
      }`),
)
const { SEARCH_DEBOUNCE_MS, searchApplyDelay } = await import('../searchDebounce.ts')
const { useDebouncedSearch } = await import('../../composables/useDebouncedSearch.ts')
const { effectScope, ref, watch } = await import('vue')

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

function withSearch(body) {
  return () => {
    mock.timers.enable({ apis: ['setTimeout'] })
    const scope = effectScope()
    try {
      body(scope.run(() => useDebouncedSearch()), scope)
    } finally {
      scope.stop()
      mock.timers.reset()
    }
  }
}

// --- searchApplyDelay ---------------------------------------------------------

test('the wait is one second', () => {
  assert.equal(SEARCH_DEBOUNCE_MS, 1000)
  assert.equal(searchApplyDelay('abc', ''), SEARCH_DEBOUNCE_MS)
  assert.equal(searchApplyDelay('abcd', 'abc'), SEARCH_DEBOUNCE_MS)
})

test('an empty box or a change of surrounding spaces applies at once', () => {
  assert.equal(searchApplyDelay('', 'x'), 0)
  assert.equal(searchApplyDelay('   ', 'x'), 0)
  assert.equal(searchApplyDelay('abc ', 'abc'), 0)
})

// --- useDebouncedSearch ---------------------------------------------------------

test('typed text is applied one second after the last key, not before', withSearch((s) => {
  s.typed.value = 'ab'
  mock.timers.tick(999)
  assert.equal(s.applied.value, '')
  mock.timers.tick(1)
  assert.equal(s.applied.value, 'ab')
}))

test('another key restarts the wait', withSearch((s) => {
  s.typed.value = 'a'
  mock.timers.tick(500)
  s.typed.value = 'ab'
  mock.timers.tick(999)
  assert.equal(s.applied.value, '')
  mock.timers.tick(1)
  assert.equal(s.applied.value, 'ab')
}))

test('flush applies at once', withSearch((s) => {
  s.typed.value = 'ab'
  s.flush()
  assert.equal(s.applied.value, 'ab')
  mock.timers.tick(5000)
  assert.equal(s.applied.value, 'ab')
}))

test('a change of surrounding spaces only leaves the applied search alone', withSearch((s) => {
  s.typed.value = 'ab'
  s.flush()
  let writes = 0
  watch(s.applied, () => writes++, { flush: 'sync' })
  s.typed.value = 'ab ' // same after trim: no wait, and no new search either
  s.flush()
  mock.timers.tick(5000)
  assert.equal(s.applied.value, 'ab')
  assert.equal(writes, 0)
}))

test('typing back to the applied text cancels the pending wait', withSearch((s) => {
  s.typed.value = 'ab'
  s.flush()
  let writes = 0
  watch(s.applied, () => writes++, { flush: 'sync' })
  s.typed.value = 'abc'
  s.typed.value = 'ab'
  mock.timers.tick(5000)
  assert.equal(writes, 0)
}))

test('emptying the box applies at once and cancels the pending wait', withSearch((s) => {
  s.typed.value = 'ab'
  s.flush()
  s.typed.value = 'abc'
  s.typed.value = ''
  assert.equal(s.applied.value, '')
  mock.timers.tick(5000)
  assert.equal(s.applied.value, '')
}))

test('disposing the scope cancels the pending apply', withSearch((s, scope) => {
  s.typed.value = 'ab'
  scope.stop()
  mock.timers.tick(5000)
  assert.equal(s.applied.value, '')
}))

test('an existing ref is used as the typed text', () => {
  mock.timers.enable({ apis: ['setTimeout'] })
  const scope = effectScope()
  try {
    const model = ref('start')
    const s = scope.run(() => useDebouncedSearch(model))
    assert.equal(s.typed, model)
    assert.equal(s.applied.value, 'start')
    model.value = 'next'
    mock.timers.tick(SEARCH_DEBOUNCE_MS)
    assert.equal(s.applied.value, 'next')
  } finally {
    scope.stop()
    mock.timers.reset()
  }
})

// --- wiring ---------------------------------------------------------------------

const DATA_SEARCHES = [
  '../../views/SessionSearchView.vue',
  '../../components/slack/SlackThreadsPane.vue',
  '../../components/stats/SessionsTab.vue',
  '../../controller/components/NoteListView.vue',
  '../../controller/components/RunBrowserView.vue',
  '../../components/sessions/useRunHistoryList.ts',
  '../../components/notes/NotesBrowser.vue',
  '../../views/BoardView.vue',
  '../../views/LibraryView.vue',
  '../../views/TrashView.vue',
  '../../components/sessions/LinkedSessionsMenu.vue',
  '../../components/files/CompareFilePicker.vue',
  '../../components/ImageCompareHost.vue',
]

test('every data search goes through the shared debounce', () => {
  for (const f of DATA_SEARCHES) assert.match(read(f), /useDebouncedSearch\(/, f)
})

// Per site: the list / query reads the applied text (`applies`), never the typed
// text (`notTyped`), and Enter in its box applies at once (`enter`).
const WIRING = [
  {
    file: '../../views/SessionSearchView.vue',
    applies: [/const q = applied\.value\.trim\(\)/, /watch\(\[applied, projectFilter\]/],
    notTyped: [/const q = query\.value/, /watch\(\[query/],
    enter: [/query\.value\.trim\(\) !== applied\.value\.trim\(\)/, /if \(!e\.repeat\) flush\(\)/],
  },
  {
    file: '../../components/slack/SlackThreadsPane.vue',
    applies: [/watch\(appliedSearch, \(q\) => void store\.fetchList\(q\)\)/],
    notTyped: [/fetchList\(search/, /watch\(search/],
    enter: [/@submit="applySearch"/],
  },
  {
    file: '../../components/slack/SlackSidebar.vue',
    applies: [],
    notTyped: [],
    enter: [/v-model="search"[^>]*@keydown\.enter="enterUnlessIme\(\$event, \(\) => emit\('submit'\)\)"/s],
  },
  {
    file: '../../components/stats/SessionsTab.vue',
    applies: [/applied: searched/],
    notTyped: [/watch\(search/, /search: search\.value,\s*$/m],
    enter: [/enterUnlessIme\(\$event, applySearch\)/],
  },
  {
    file: '../../controller/components/NoteListView.vue',
    applies: [/watch\(applied, \(q\) => emit\('filter'/, /emit\('filter', props\.projectId, applied\.value\)/],
    notTyped: [/watch\(search/, /search\.value/],
    enter: [/@submit="flush"/],
  },
  {
    file: '../../controller/components/SearchField.vue',
    applies: [],
    notTyped: [],
    enter: [/@keydown\.enter="enterUnlessIme\(\$event, \(\) => emit\('submit'\)\)"/],
  },
  {
    file: '../../controller/components/RunBrowserView.vue',
    applies: [/const q = applied\.value\.trim\(\)/, /searching = computed\(\(\) => applied\.value/],
    notTyped: [/query\.value/],
    enter: [/@submit="flush"/],
  },
  {
    file: '../../components/sessions/useRunHistoryList.ts',
    applies: [/const q = appliedSessionSearch\.value\.trim\(\)/, /resetOn: \[appliedSessionSearch/],
    notTyped: [/sessionSearch\.value/, /\[sessionSearch,/],
    enter: [/applySessionSearch,/],
  },
  {
    file: '../../components/sessions/RunSessionRail.vue',
    applies: [],
    notTyped: [],
    enter: [/v-model="sessionSearch"[^>]*@keydown\.enter="enterUnlessIme\(\$event, applySessionSearch\)"/s],
  },
  {
    file: '../../components/notes/NotesBrowser.vue',
    applies: [/filterRows\(props\.rows, filters\.value, appliedSearch\.value/, /optionCounts\(props\.rows, filters\.value, appliedSearch\.value/, /get: \(\) => appliedSearch\.value/],
    notTyped: [/filters\.value, search\.value/],
    enter: [/enterUnlessIme\(\$event, applySearch\)/],
  },
  {
    file: '../../views/BoardView.vue',
    applies: [/filterCards\(grouped\.value, applied\.value/, /:query="applied"/],
    notTyped: [/query\.value/, /:query="query"/],
    enter: [/enterUnlessIme\(\$event, flush\)/],
  },
  {
    file: '../../views/LibraryView.vue',
    applies: [/configRows\(configItems\.value, kind\.value, appliedSearch\.value\)/, /tabRows\(items\.value, kind\.value, appliedSearch\.value\)/],
    notTyped: [/[^d]search\.value/],
    enter: [/@submit="applySearch"/],
  },
  {
    file: '../../components/listDetail/ListDetailSidebar.vue',
    applies: [],
    notTyped: [],
    enter: [/v-model="search"[^>]*@keydown\.enter="enterUnlessIme\(\$event, \(\) => emit\('submit'\)\)"/s],
  },
  {
    file: '../../views/TrashView.vue',
    // Both sources (sessions and the other kinds) and the tabs' result lines read the applied text.
    applies: [/filterTrash\(groups\.value, appliedQuery\.value/, /filterTrashItems\(sortTrashItems\(items\.value, sort\.value\), appliedQuery\.value/, /searching = computed\(\(\) => appliedQuery\.value/, /:query="appliedQuery"/],
    notTyped: [/filterTrash\(groups\.value, query\.value/, /filterTrashItems\([^\n]*, query\.value/, /searching = computed\(\(\) => query\.value/, /\s:query="query"/],
    enter: [/@submit="applyQuery"/],
  },
  {
    file: '../../components/trash/TrashToolbar.vue',
    applies: [],
    notTyped: [],
    enter: [/@keydown\.enter="enterUnlessIme\(\$event, \(\) => emit\('submit'\)\)"/],
  },
  ...['../../components/sessions/LinkedSessionsMenu.vue', '../../components/files/CompareFilePicker.vue', '../../components/ImageCompareHost.vue'].map((file) => ({
    file,
    applies: [/const q = applied\.value\.trim\(\)\.toLowerCase\(\)/],
    notTyped: [/const q = query\.value/],
    enter: [/enterUnlessIme\(\$event, flush\)/],
  })),
]

test('each data search filters on the applied text and applies on Enter', () => {
  for (const { file, applies, notTyped, enter } of WIRING) {
    const src = read(file)
    for (const re of applies) assert.match(src, re, `${file}: reads the applied text (${re})`)
    for (const re of notTyped) assert.doesNotMatch(src, re, `${file}: must not filter on the typed text (${re})`)
    for (const re of enter) assert.match(src, re, `${file}: Enter applies (${re})`)
  }
})

test('a revealed note is not hidden by a search still waiting', () => {
  assert.match(read('../../components/notes/NotesBrowser.vue'), /applySearch\(\)\s*\n\s*reveal\(key\)/)
})

test('no hand-rolled search timer is left', () => {
  for (const f of [
    '../../views/SessionSearchView.vue',
    '../../components/slack/SlackThreadsPane.vue',
    '../../components/stats/SessionsTab.vue',
    '../../controller/components/NoteListView.vue',
  ]) {
    const src = read(f)
    assert.doesNotMatch(src, /searchTimer|DEBOUNCE_MS|setTimeout\(runSearch/, f)
  }
})

test('stale-answer guards are kept', () => {
  assert.match(read('../../views/SessionSearchView.vue'), /mine !== seq/)
  assert.match(read('../../components/stats/SessionsTab.vue'), /ticket/)
})

test('static UI searches stay instant', () => {
  for (const f of [
    '../../components/CommandPalette.vue',
    '../../components/settings/SettingsSearch.vue',
    '../../components/ProjectSwitcher.vue',
    '../../components/windows/WindowsOverlay.vue',
    '../../components/CapturePicker.vue',
    '../../views/ServersView.vue',
    '../../components/settings/McpSettings.vue',
  ]) assert.doesNotMatch(read(f), /useDebouncedSearch/, f)
})
