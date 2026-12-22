// Runtime tests of the SQLite renderer (fileViewer/renderers/SqliteRenderer.vue)
// on the real FileViewer.vue: .db / .sqlite / .sqlite3 files open the table list
// without a text read; a file with no extension opens after its text read fails
// and the header sniff says SQLite; cells keep NULL, blob size and cut text
// apart; errors show the reason above the fallback screen; stale replies are
// dropped. The backend (sqlite_schema / sqlite_rows / sqlite_sniff) is faked.
//
// Run: node --test src/lib/__tests__/fileViewerSqliteRuntime.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { setupViewerVite, mount, settle, openerCalls, textOf, L, COMMON, PROJECT, T } from './fileViewerRuntime/harness.mjs'

setupViewerVite()

const S = L.sqlite
const VI = JSON.parse(readFileSync(new URL('../../i18n/locales/vi/files.json', import.meta.url), 'utf8')).viewer.sqlite
const fill = (msg, vars) => msg.replace(/\{(\w+)\}/g, (_, k) => String(vars[k]))
/** A count as vue-i18n shows it: "one | other" takes the first form for 1 only; a single form (vi) always. */
const plural = (msg, n) => {
  const forms = msg.split(' | ')
  return fill(forms.length === 2 && n !== 1 ? forms[1] : forms[0], { n })
}

const SCHEMA = { tables: [
  { name: 'events', kind: 'table', columns: 2, rows: 250 },
  { name: 'we"ird <b>table</b>', kind: 'table', columns: 1, rows: 1 },
  { name: 'slow_view', kind: 'view', columns: 1, rows: null },
] }
const int = (n) => ({ t: 'int', v: String(n) })
/** A page of `events`: `count` rows from `offset`, `more` left after it. */
const eventsPage = (offset, count, more) => ({
  columns: ['id', 'note'],
  columnsCut: false,
  rows: Array.from({ length: count }, (_, i) => [int(offset + i + 1), { t: 'text', v: `n${offset + i + 1}`, cut: false }]),
  hasMore: more,
})

/** The viewer on `path` with a fake SQLite backend; `rows(args)` answers sqlite_rows. */
function open(path, { schema = () => SCHEMA, rows = (a) => eventsPage(a.offset, 100, true), sniff = () => false, files = {}, locale } = {}) {
  return mount({ path }, { files, locale, overrides: { sqlite_schema: schema, sqlite_rows: rows, sqlite_sniff: sniff } })
}

const tdTexts = (m) => m.byTag('td').map(textOf)
const fallbackShown = (m) => m.text().includes(L.previewNotAvailable)
const tableNames = (m) => m.all((n) => n.tagName === 'BUTTON' && n.parentNode?.tagName === 'LI').map((n) => textOf(n))
const tableButton = (m, name) => m.all((n) => n.tagName === 'BUTTON' && n.parentNode?.tagName === 'LI' && textOf(n).startsWith(name))[0] ?? null

test('a .db opens the table list without reading text', T, async () => {
  for (const path of ['data/app.db', 'B.SQLite', 'c.sqlite3']) {
    const m = await open(path)
    await m.until(() => tdTexts(m).length > 0, `${path}: rows shown`)
    assert.equal(m.calls('read_project_file').length, 0, `${path}: no text read`)
    assert.equal(m.calls('start_file_viewer_watch').length, 0, `${path}: no disk watch`)
    assert.deepEqual(m.calls('sqlite_schema').map((c) => c.args), [{ projectPath: PROJECT, filePath: path }])
    assert.deepEqual(m.calls('sqlite_rows').map((c) => c.args), [{ projectPath: PROJECT, filePath: path, table: 'events', offset: 0, limit: 100 }])
    const text = m.text()
    assert.ok(text.includes(S.tables) && text.includes(S.readOnly), 'heading and read-only badge')
    assert.ok(text.includes(plural(S.rows, 250)), 'row count')
    assert.ok(tableNames(m)[0].includes(`${plural(S.columns, 2)} · ${plural(S.rows, 250)}`), 'column count beside the row count')
    assert.ok(tableNames(m)[2].includes(plural(S.columns, 1)), 'a view shows its column count too')
    assert.ok(text.includes(fill(S.page, { from: 1, to: 100 })), 'page range')
    assert.deepEqual(m.byTag('th').map(textOf), ['id', 'note'])
    assert.deepEqual(tdTexts(m).slice(0, 2), ['1', 'n1'])
    assert.equal(m.all((n) => ['INPUT', 'TEXTAREA'].includes(n.tagName)).length, 0, 'no SQL input, nothing to edit')
    m.unmount()
  }
})

test('names from the file are shown as text, never as markup', T, async () => {
  const m = await open('a.db')
  await m.until(() => tableNames(m).length === 3, 'list shown')
  assert.ok(tableNames(m)[1].startsWith('we"ird <b>table</b>'))
  assert.equal(m.byTag('b').length, 0)
  m.unmount()
})

test('next page asks offset 100 and shows Rows 101–200; previous goes back', T, async () => {
  const m = await open('a.db')
  await m.until(() => tdTexts(m).length > 0, 'rows shown')
  assert.ok(m.button(S.prevPage).disabled, 'no previous page at 0')
  await m.click(m.button(S.nextPage))
  await m.until(() => m.text().includes(fill(S.page, { from: 101, to: 200 })), 'second page')
  assert.deepEqual(m.calls('sqlite_rows').map((c) => c.args.offset), [0, 100])
  assert.equal(tdTexts(m)[0], '101')
  await m.click(m.button(S.prevPage))
  await m.until(() => m.text().includes(fill(S.page, { from: 1, to: 100 })), 'back to the first page')
  assert.deepEqual(m.calls('sqlite_rows').map((c) => c.args.offset), [0, 100, 0])
  m.unmount()
})

test('the last page has no next button', T, async () => {
  const m = await open('a.db', { rows: (a) => eventsPage(a.offset, 50, false) })
  await m.until(() => tdTexts(m).length > 0, 'rows shown')
  const next = m.button(S.nextPage)
  assert.ok(next.disabled, 'next disabled')
  await m.click(next)
  assert.equal(m.calls('sqlite_rows').length, 1)
  m.unmount()
})

test('choosing a table reads its first page', T, async () => {
  const m = await open('a.db')
  await m.until(() => tableNames(m).length === 3, 'list shown')
  await m.click(tableButton(m, 'slow_view'))
  await m.until(() => m.calls('sqlite_rows').length === 2, 'asked')
  assert.deepEqual(m.calls('sqlite_rows')[1].args, { projectPath: PROJECT, filePath: 'a.db', table: 'slow_view', offset: 0, limit: 100 })
  assert.equal(tableButton(m, 'slow_view').attrs['aria-current'], 'true')
  m.unmount()
})

test('cells show NULL, blob size and cut text', T, async () => {
  const m = await open('a.db', { rows: () => ({
    columns: ['c'], columnsCut: true, hasMore: false,
    rows: [[{ t: 'null' }], [{ t: 'text', v: '', cut: false }], [{ t: 'blob', n: 3 }], [{ t: 'text', v: 'long', cut: true }], [{ t: 'real', v: 'inf' }],
      [{ t: 'text', v: 'w'.repeat(500), cut: false }]],
  }) })
  await m.until(() => tdTexts(m).length === 6, 'rows shown')
  assert.deepEqual(tdTexts(m), ['NULL', '', fill(S.blob, { n: 3 }), 'long…', 'inf', 'w'.repeat(500)])
  // Every value the column width may clip can be read in full on hover; NULL, blob and '' have nothing more to show.
  assert.deepEqual(m.byTag('td').map((n) => n.attrs.title), [undefined, undefined, undefined, 'long', 'inf', 'w'.repeat(500)])
  assert.deepEqual(m.byTag('th').map(textOf), ['c', '…'], 'columns cut')
  m.unmount()
})

test('counts take the singular for 1 and the plural otherwise (en, vi)', T, async () => {
  for (const [locale, msgs, one, two] of [['en', S, '1 col · 1 row', '2 cols · 250 rows'], ['vi', VI, '1 cột · 1 dòng', '2 cột · 250 dòng']]) {
    const m = await open('a.db', { locale })
    await m.until(() => tableNames(m).length === 3, `${locale}: list shown`)
    assert.equal(plural(msgs.columns, 1) + ' · ' + plural(msgs.rows, 1), one, `${locale}: the message forms`)
    assert.ok(tableNames(m)[1].includes(one), `${locale}: ${tableNames(m)[1]}`)
    assert.ok(tableNames(m)[0].includes(two), `${locale}: ${tableNames(m)[0]}`)
    assert.ok(!m.text().includes('|'), `${locale}: no raw plural separator`)
    m.unmount()
  }
})

test('an unknown count shows ? with the not-counted title', T, async () => {
  const m = await open('a.db')
  await m.until(() => tableNames(m).length === 3, 'list shown')
  assert.ok(!S.notCounted.includes('took too long'), 'the title covers a failed count too, not only a slow one')
  const q = m.all((n) => n.tagName === 'SPAN' && n.attrs?.title === S.notCounted)
  assert.equal(q.length, 1)
  assert.equal(textOf(q[0]), '?')
  assert.ok(!tableNames(m)[2].includes(plural(S.rows, 0)))
  m.unmount()
})

test('an empty database says so', T, async () => {
  const m = await open('empty.db', { schema: () => ({ tables: [] }) })
  await m.until(() => m.text().includes(S.noTables), 'empty note')
  assert.equal(m.calls('sqlite_rows').length, 0)
  m.unmount()
})

test('a SQLite file with no extension opens after the text read fails', T, async () => {
  const m = await open('var/data', {
    files: { 'var/data': new Error('Binary file — cannot preview') },
    sniff: (a) => a.filePath === 'var/data',
  })
  await m.until(() => tdTexts(m).length > 0, 'rows shown')
  assert.equal(m.calls('read_project_file').length, 1)
  assert.deepEqual(m.calls('sqlite_sniff').map((c) => c.args), [{ projectPath: PROJECT, filePath: 'var/data' }])
  assert.equal(m.calls('sqlite_schema')[0].args.filePath, 'var/data')
  assert.equal(m.text().includes('Binary file'), false, 'the read error is not shown')
  m.unmount()
})

test('a binary that is not SQLite keeps the read error', T, async () => {
  const m = await open('blob.bin2', { files: { 'blob.bin2': new Error('Binary file — cannot preview') }, sniff: () => false })
  await settle(6)
  assert.ok(m.text().includes('Binary file — cannot preview'))
  assert.equal(m.calls('sqlite_schema').length, 0)
  m.unmount()
  const failing = await open('x.out', { files: { 'x.out': new Error('Binary file — cannot preview') }, sniff: () => { throw 'File not found: x.out' } })
  await settle(6)
  assert.ok(failing.text().includes('Binary file — cannot preview'), 'a failed sniff keeps the read error')
  failing.unmount()
})

test('a text file opens as text and is never sniffed', T, async () => {
  const m = await open('notes.txt', { files: { 'notes.txt': 'hello' } })
  await settle(6)
  assert.equal(m.calls('sqlite_sniff').length, 0)
  assert.equal(m.calls('sqlite_schema').length, 0)
  m.unmount()
})

test('a .db that is not SQLite shows the fallback screen', T, async () => {
  const warn = console.warn
  console.warn = () => {}
  try {
    const m = await open('fake.db', { schema: () => { throw 'not_sqlite' } })
    await m.until(() => fallbackShown(m), 'fallback screen')
    assert.equal(m.text().includes(fill(S.openFailed, { reason: '' }).trim()), false, 'no open-failed line')
    m.unmount()
  } finally {
    console.warn = warn
  }
})

test('an open failure shows the reason and the fallback buttons (en, vi)', T, async () => {
  const warn = console.warn
  const warned = []
  console.warn = (...a) => warned.push(a.map(String).join(' '))
  try {
    for (const [locale, msgs, openLabel] of [['en', S, L.openInDefaultApp], ['vi', VI, null]]) {
      const m = await open('locked.db', { locale, schema: () => { throw 'open_failed: database is locked' } })
      await m.until(() => fallbackShown(m) || m.text().includes(fill(msgs.openFailed, { reason: 'database is locked' })), `${locale}: shown`)
      assert.ok(m.text().includes(fill(msgs.openFailed, { reason: 'database is locked' })), locale)
      if (openLabel) {
        await m.click(m.button(openLabel))
        assert.deepEqual(openerCalls(m), [['plugin:opener|open_path', `${PROJECT}/locked.db`]])
      }
      m.unmount()
    }
  } finally {
    console.warn = warn
  }
  assert.ok(warned.some((w) => w.includes('database is locked')), 'the error is logged, not swallowed')
})

test('a file that changed while it was opened says so above the fallback screen (en, vi)', T, async () => {
  const warn = console.warn
  console.warn = () => {}
  try {
    for (const [locale, msgs] of [['en', S], ['vi', VI]]) {
      const m = await open('moving.db', { locale, schema: () => { throw 'file_changed' } })
      await m.until(() => m.text().includes(msgs.fileChanged), `${locale}: shown`)
      assert.equal(m.text().includes('file_changed'), false, `${locale}: no raw code`)
      assert.equal(m.text().includes(fill(msgs.openFailed, { reason: '' }).trim()), false, `${locale}: not "cannot open"`)
      m.unmount()
    }
  } finally {
    console.warn = warn
  }
})

test('a table that fails to read says so in its own words and keeps the list (en, vi)', T, async () => {
  const warn = console.warn
  console.warn = () => {}
  try {
    const cases = [
      ['timeout', (msgs) => msgs.rowsTimeout],
      ['unknown_table', (msgs) => msgs.unknownTable],
      ['not_sqlite', (msgs) => msgs.notSqliteNow],
      ['file_changed', (msgs) => msgs.fileChanged],
      ['open_failed: no such table: gone', (msgs) => fill(msgs.rowsFailed, { reason: 'no such table: gone' })],
    ]
    for (const [locale, msgs] of [['en', S], ['vi', VI]]) {
      for (const [err, want] of cases) {
        const m = await open('a.db', { locale, rows: () => { throw err } })
        await m.until(() => m.text().includes(want(msgs)), `${locale} ${err}: shown`)
        assert.equal(m.text().includes(fill(msgs.openFailed, { reason: '' }).trim()), false, `${locale} ${err}: not "cannot open"`)
        assert.equal(m.text().includes(err.split(':')[0]), false, `${locale} ${err}: no raw code`)
        assert.equal(tableNames(m).length, 3)
        m.unmount()
      }
    }
  } finally {
    console.warn = warn
  }
})

test('choosing another table drops the last table\'s rows while its page loads', T, async () => {
  let releaseView
  const m = await open('a.db', {
    rows: (a) => (a.table === 'slow_view'
      ? new Promise((resolve) => { releaseView = () => resolve({ columns: ['x'], columnsCut: false, rows: [[int(7)]], hasMore: false }) })
      : eventsPage(a.offset, 100, true)),
  })
  await m.until(() => tdTexts(m).length > 0, 'events shown')
  await m.click(tableButton(m, 'slow_view'))
  await m.until(() => typeof releaseView === 'function', 'slow_view asked')
  assert.equal(tdTexts(m).length, 0, 'events rows are gone')
  assert.deepEqual(m.byTag('th').map(textOf), [], 'events columns are gone')
  assert.ok(m.text().includes(COMMON.loading), 'loading shown')
  releaseView()
  await m.until(() => tdTexts(m).length === 1, 'slow_view shown')
  assert.deepEqual(m.byTag('th').map(textOf), ['x'])
  m.unmount()
})

test('paging the same table keeps its rows until the next page arrives', T, async () => {
  let releaseNext
  const m = await open('a.db', {
    rows: (a) => (a.offset === 100
      ? new Promise((resolve) => { releaseNext = () => resolve(eventsPage(100, 100, false)) })
      : eventsPage(a.offset, 100, true)),
  })
  await m.until(() => tdTexts(m).length > 0, 'first page')
  await m.click(m.button(S.nextPage))
  await m.until(() => typeof releaseNext === 'function', 'next page asked')
  assert.equal(tdTexts(m)[0], '1', 'first page still shown')
  releaseNext()
  await m.until(() => tdTexts(m)[0] === '101', 'second page')
  m.unmount()
})

test('a late reply for the previous file is ignored', T, async () => {
  let releaseA
  const m = await open('a.db', {
    rows: (a) => (a.filePath === 'a.db'
      ? new Promise((resolve) => { releaseA = () => resolve(eventsPage(0, 1, false)) })
      : { columns: ['b'], columnsCut: false, rows: [[{ t: 'text', v: 'from b', cut: false }]], hasMore: false }),
  })
  await m.until(() => typeof releaseA === 'function', 'a.db asked')
  await m.open({ path: 'b.db' })
  await m.until(() => tdTexts(m).includes('from b'), 'b shown')
  releaseA()
  await settle(6)
  assert.deepEqual(tdTexts(m), ['from b'])
  assert.deepEqual(m.byTag('th').map(textOf), ['b'])
  m.unmount()
})

test('a new file resets the table, page and error', T, async () => {
  const m = await open('a.db', { schema: (a) => {
    if (a.filePath === 'bad.db') throw 'open_failed: file is not a database'
    return SCHEMA
  } })
  await m.until(() => tdTexts(m).length > 0, 'rows shown')
  await m.click(m.button(S.nextPage))
  await m.until(() => m.text().includes(fill(S.page, { from: 101, to: 200 })), 'second page')
  const warn = console.warn
  console.warn = () => {}
  await m.open({ path: 'bad.db' })
  await m.until(() => fallbackShown(m), 'bad.db fails')
  console.warn = warn
  await m.open({ path: 'c.db' })
  await m.until(() => m.text().includes(fill(S.page, { from: 1, to: 100 })), 'c.db from its first page')
  assert.equal(fallbackShown(m), false)
  assert.deepEqual(m.calls('sqlite_rows').map((c) => [c.args.filePath, c.args.offset]), [['a.db', 0], ['a.db', 100], ['c.db', 0]])
  m.unmount()
})

test('long table and column names are shown cut; the request keeps the full name', T, async () => {
  const long = 'L'.repeat(5000)
  const col = 'C'.repeat(5000)
  const m = await open('a.db', {
    schema: () => ({ tables: [{ name: long, kind: 'table', columns: 1, rows: 1 }] }),
    rows: () => ({ columns: [col], columnsCut: false, rows: [[int(1)]], hasMore: false }),
  })
  await m.until(() => tdTexts(m).length === 1, 'rows shown')
  assert.equal(m.calls('sqlite_rows')[0].args.table, long)
  assert.ok(tableNames(m)[0].startsWith(`${'L'.repeat(200)}…`))
  assert.ok(!tableNames(m)[0].includes('L'.repeat(201)))
  assert.deepEqual(m.byTag('th').map(textOf), [`${'C'.repeat(200)}…`])
  assert.ok(m.all((n) => (n.attrs?.title ?? '').length > 201).length === 0, 'no title carries the whole name')
  m.unmount()
})

test('a sniff reply for the previous file is ignored', T, async () => {
  let releaseSniff
  const m = await open('var/data', {
    files: { 'var/data': new Error('Binary file — cannot preview'), 'notes.txt': 'hello notes' },
    sniff: () => new Promise((resolve) => { releaseSniff = () => resolve(true) }),
  })
  await m.until(() => typeof releaseSniff === 'function', 'var/data sniffed')
  await m.open({ path: 'notes.txt' })
  await m.until(() => m.text().includes('hello notes'), 'notes.txt shown')
  releaseSniff()
  await settle(6)
  assert.ok(m.text().includes('hello notes'), 'the text file stays')
  assert.equal(m.calls('sqlite_schema').length, 0, 'the late sniff does not open the SQLite view')
  m.unmount()
})

test('a magic-detected file does not make the next other file a SQLite view', T, async () => {
  const m = await open('var/data', {
    files: { 'var/data': new Error('Binary file — cannot preview') },
    sniff: (a) => a.filePath === 'var/data',
  })
  await m.until(() => tdTexts(m).length > 0, 'var/data rows shown')
  await m.open({ path: 'dist/app.zip' })
  await m.until(() => fallbackShown(m), 'zip shows the fallback screen')
  assert.deepEqual(m.calls('sqlite_schema').map((c) => c.args.filePath), ['var/data'])
  assert.equal(tdTexts(m).length, 0)
  m.unmount()
})
