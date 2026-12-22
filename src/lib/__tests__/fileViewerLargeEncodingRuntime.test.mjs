// Runtime tests of the encoding picker (normal and large files) and of the disk
// watch around a large file, on the real FileViewer.vue. Fixture:
// ./fileViewerRuntime/largeFixture.mjs.
//
// Run: node --test src/lib/__tests__/fileViewerLargeEncodingRuntime.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { setupViewerVite, mount, dispatch, textOf, settle, L } from './fileViewerRuntime/harness.mjs'
import { MIB, TL, bigFile, largeMount, rowH, bodyEl, spacer, indexCalls, menuItem, chooseEnc } from './fileViewerRuntime/largeFixture.mjs'

setupViewerVite()

test('choosing UTF-8 then Shift_JIS re-reads with that encoding, and the choice is kept on reopen', TL, async () => {
  const sjis = { content: '名前,値', truncated: false, size: 12, encoding: 'Shift_JIS', detected: 'Shift_JIS' }
  const m = await mount({ path: 'enc/sjis.csv', line: 1 }, {
    files: { 'enc/sjis.csv': sjis, 'enc/other.txt': 'x' },
    overrides: {
      read_project_file: (a) => (a.filePath === 'enc/other.txt'
        ? { path: a.filePath, content: 'x', truncated: false, size: 1, encoding: 'UTF-8', detected: 'UTF-8' }
        : { path: a.filePath, ...sjis, content: a.encoding === 'UTF-8' ? '��' : sjis.content, encoding: a.encoding ?? 'Shift_JIS' }),
    },
  })
  const choose = (name) => chooseEnc(m, name)
  assert.match(textOf(m.button(L.encoding)), /Shift_JIS/)
  await choose('UTF-8')
  assert.equal(m.calls('read_project_file').at(-1).args.encoding, 'UTF-8')
  assert.match(m.text(), /�/)
  await choose('Shift_JIS')
  assert.equal(m.calls('read_project_file').at(-1).args.encoding, 'Shift_JIS')
  assert.match(m.text(), /名前,値/)
  // Reopened in this session: read with the choice at once.
  await m.open({ path: 'enc/other.txt', line: null })
  assert.equal('encoding' in m.calls('read_project_file').at(-1).args, false, 'another file stays on Auto')
  await m.open({ path: 'enc/sjis.csv', line: 1 })
  assert.equal(m.calls('read_project_file').at(-1).args.encoding, 'Shift_JIS')
  m.unmount()
})

test('a large file re-indexes with the chosen encoding', TL, async () => {
  const file = bigFile({ count: 5, size: 3 * MIB })
  const m = await largeMount('enc/large.txt', file)
  await m.until(() => m.rows().length === 5, 'rows shown')
  await m.click(m.button(L.encoding))
  const item = menuItem('EUC-JP')
  await m.click(item)
  await m.until(() => indexCalls(m).at(-1)?.args.encoding === 'EUC-JP', 'indexed again with EUC-JP')
  assert.equal(m.calls('read_project_file').length, 1, 'no 2 MiB re-read for a large file')
  await m.until(() => textOf(m.button(L.encoding)) === 'EUC-JP', 'toolbar shows the choice')
  m.unmount()
})

test('an encoding change drops lines still on their way for the old encoding', TL, async () => {
  const file = bigFile({ count: 1000, size: 3 * MIB, at: (i, enc) => ({ text: `${enc ?? 'auto'} ${i}`, cut: false }) })
  const m = await largeMount('enc/late.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  const h = rowH(m)
  const el = bodyEl(m)
  file.holdNext = true
  Object.assign(el, { scrollTop: 500 * h, clientHeight: 400, scrollHeight: 1000 * h })
  dispatch(el, 'scroll')
  await settle(4)
  assert.ok(file.release, 'a read for the scrolled-to rows is on its way')
  await m.click(m.button(L.encoding))
  const item = menuItem('GBK')
  await m.click(item)
  file.release()
  await settle(8)
  await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 501 && textOf(r) === '501GBK 500'), 'line 501 in the new encoding')
  assert.ok(!m.rows().some((r) => textOf(r).includes('auto')), 'no line of the old encoding left')
  m.unmount()
})

test('an encoding change keeps the scroll place in a large file', TL, async () => {
  const file = bigFile({ count: 1000, size: 3 * MIB, at: (i, enc) => ({ text: `${enc ?? 'auto'} ${i}`, cut: false }) })
  const m = await largeMount('enc/keep.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  const h = rowH(m)
  const el = bodyEl(m)
  Object.assign(el, { scrollTop: 500 * h, clientHeight: 400, scrollHeight: 1000 * h })
  dispatch(el, 'scroll')
  await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 501), 'at line 501')
  await chooseEnc(m, 'GBK')
  await m.until(() => m.rows().some((r) => textOf(r) === '501GBK 500'), 'line 501 in GBK')
  assert.equal(m.rows().some((r) => r.attrs['data-line'] === 1), false, 'did not jump to the top')
  m.unmount()
})

test('Auto in the menu names what the index detected', TL, async () => {
  const file = bigFile({ count: 5, size: 3 * MIB })
  Object.assign(file, { readDetected: 'UTF-8', detected: 'EUC-JP' })
  const m = await largeMount('enc/auto.txt', file)
  await m.until(() => m.rows().length === 5, 'rows shown')
  await m.click(m.button(L.encoding))
  const auto = menuItem('')
  assert.equal(textOf(auto), L.encodingAuto.replace('{name}', 'EUC-JP'))
  m.unmount()
})

test('an encoding change keeps the scroll height while the new index is built', TL, async () => {
  const file = bigFile({ count: 1000, size: 3 * MIB })
  const m = await largeMount('enc/height.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  const before = spacer(m).style.height
  assert.equal(before, `${1000 * rowH(m)}px`)
  file.holdIndex = true
  await chooseEnc(m, 'Big5')
  await settle(4)
  assert.ok(file.release, 'new index on its way')
  assert.equal(spacer(m).style.height, before, 'spacer keeps its height (no clamp to the top)')
  file.release()
  await m.until(() => indexCalls(m).at(-1).args.encoding === 'Big5', 'indexed with Big5')
  m.unmount()
})

test('no file watcher for a large file; a normal file is watched after its first read', TL, async () => {
  const watches = (m) => m.tauri.calls.filter((c) => c.cmd === 'start_file_viewer_watch')
  const m = await largeMount('data/nowatch.txt', bigFile({ count: 5, size: 3 * MIB }))
  await m.until(() => m.rows().length === 5, 'rows shown')
  assert.equal(watches(m).length, 0, 'never started for a large file')
  m.unmount()
  const n = await mount({ path: 'small.txt' }, { files: { 'small.txt': 'x' } })
  assert.deepEqual(watches(n).map((c) => c.args), [{ projectPath: '/repo', filePath: 'small.txt' }])
  const read = n.calls('read_project_file')[0]
  assert.ok(n.tauri.calls.indexOf(read) < n.tauri.calls.indexOf(watches(n)[0]), 'watch starts after the read')
  n.unmount()
})

test('a page read of the old encoding that fails after the switch shows no notice', TL, async () => {
  const file = bigFile({ count: 1000, size: 3 * MIB })
  const m = await largeMount('enc/fail.txt', file)
  await m.until(() => m.rows().length > 0, 'rows shown')
  file.holdNext = true
  Object.assign(bodyEl(m), { scrollTop: 500 * rowH(m), clientHeight: 20 * rowH(m), scrollHeight: 1e9 })
  dispatch(bodyEl(m), 'scroll')
  await m.until(() => !!file.reject, 'read held')
  const reject = file.reject
  await chooseEnc(m, 'GBK')
  await settle(6)
  // The read queued for GBK is held too: a good read would clear the notice and hide a stale one.
  file.holdNext = true
  reject('File changed while reading')
  await m.until(() => file.reject !== reject, 'GBK read sent')
  assert.equal(m.text().includes(L.readError), false, 'no stale read-error notice')
  file.release()
  await m.until(() => m.rows().some((r) => r.attrs['data-line'] === 501), 'rows of the new encoding')
  m.unmount()
})
