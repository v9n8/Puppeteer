// Unit tests for the TR-16 mark: the `_puppeteer_auto_compact` log record the
// app writes after its own `/compact` (src-tauri/src/runs/precompact.rs).
// Run: node --test src/lib/__tests__/autoCompactMark.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { register } from 'node:module'

register(
  'data:text/javascript,' +
    encodeURIComponent(`
      export async function resolve(spec, ctx, next) {
        try { return await next(spec, ctx) } catch (e) {
          if (spec.startsWith('.') && !/\\.[cm]?[jt]s$/.test(spec)) return next(spec + '.ts', ctx)
          throw e
        }
      }`),
)
const { AUTO_COMPACT_TYPE, parseStreamLogWindow } = await import('../streamEvents.ts')

const lines = (...records) => records.map((r) => JSON.stringify(r))

test('the record type matches the Rust marker', () => {
  assert.equal(AUTO_COMPACT_TYPE, '_puppeteer_auto_compact')
})

test('a log with the marker parses to one auto_compact entry', () => {
  const log = lines(
    { type: 'user', message: { role: 'user', content: '/compact' } },
    { type: AUTO_COMPACT_TYPE, at: '2026-12-10T09:58:00Z' },
  )
  const marks = parseStreamLogWindow(log).entries.filter((e) => e.kind === 'auto_compact')
  assert.deepEqual(marks, [{ kind: 'auto_compact' }])
})

test('an agent line quoting the marker is not a mark', () => {
  const log = lines({ type: 'assistant', message: { content: [{ type: 'text', text: `{"type":"${AUTO_COMPACT_TYPE}"}` }] } })
  assert.equal(parseStreamLogWindow(log).entries.filter((e) => e.kind === 'auto_compact').length, 0)
})

test('the mark claims the send, not a compaction that may still fail', async () => {
  const { readFileSync } = await import('node:fs')
  for (const lang of ['en', 'vi']) {
    const { mark } = JSON.parse(readFileSync(new URL(`../../i18n/locales/${lang}/precompact.json`, import.meta.url), 'utf8'))
    assert.ok(mark.includes('/compact'), `${lang}: ${mark}`)
    assert.ok(!/^Compacted/.test(mark), `${lang}: ${mark}`)
  }
})
