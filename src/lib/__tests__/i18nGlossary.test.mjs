// Unit tests for scripts/i18n-glossary.mjs (vi terms that stay in English).
// Run: node --test src/lib/__tests__/i18nGlossary.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { findBannedTerms, findEnglishWords, findMisspellings } from '../../../scripts/i18n-glossary.mjs'

const GLOSSARY = {
  terms: [
    { term: 'Session', banned: ['phiên'], ignore: ['phiên bản'] },
    { term: 'Project', banned: ['dự án'] },
    { term: 'Fork', banned: ['phân nhánh'] },
    { term: 'Branch', banned: ['nhánh'] },
  ],
  allow: [{ key: 'cloudAccounts.azure.intro', phrase: 'phiên az login', reason: 'az CLI login' }],
}

const find = (message, key = 'run.title') => findBannedTerms(message, GLOSSARY, key)

test('reports a banned word with the term to use, keeping its case', () => {
  assert.deepEqual(find('Tạo phiên mới'), [{ word: 'phiên', term: 'Session' }])
  assert.deepEqual(find('Phiên đã dừng'), [{ word: 'Phiên', term: 'Session' }])
  assert.deepEqual(find('DỰ ÁN'), [{ word: 'DỰ ÁN', term: 'Project' }])
})

test('reports every occurrence', () => {
  assert.deepEqual(find('phiên của dự án, phiên khác'), [
    { word: 'phiên', term: 'Session' },
    { word: 'phiên', term: 'Session' },
    { word: 'dự án', term: 'Project' },
  ])
})

test('the English term itself is fine', () => {
  assert.deepEqual(find('Tạo Session mới trong Project'), [])
})

test('only whole words count, also next to Vietnamese letters', () => {
  // "nhánh" inside a longer word, and a banned word glued to letters with diacritics.
  assert.deepEqual(find('nhánhđ'), [])
  assert.deepEqual(find('ănhánh'), [])
  assert.deepEqual(find('(phiên)'), [{ word: 'phiên', term: 'Session' }])
  assert.deepEqual(find('{count} phiên'), [{ word: 'phiên', term: 'Session' }])
})

test('decomposed (NFD) text matches like composed text', () => {
  assert.deepEqual(find('dự án'.normalize('NFD')), [{ word: 'dự án', term: 'Project' }])
})

test('an ignore phrase hides the banned word inside it', () => {
  assert.deepEqual(find('Phiên bản 1.2'), [])
  assert.deepEqual(find('phiên bản của phiên'), [{ word: 'phiên', term: 'Session' }])
})

test('the longer banned phrase wins, so it is reported once', () => {
  assert.deepEqual(find('phân nhánh từ nhánh chính'), [
    { word: 'phân nhánh', term: 'Fork' },
    { word: 'nhánh', term: 'Branch' },
  ])
})

test('an allow entry exempts its phrase only in its own key', () => {
  const message = 'Mỗi tài khoản là một phiên az login riêng, dùng trong phiên'
  assert.deepEqual(find(message, 'cloudAccounts.azure.intro'), [{ word: 'phiên', term: 'Session' }])
  assert.deepEqual(find(message, 'cloudAccounts.aws.intro'), [
    { word: 'phiên', term: 'Session' },
    { word: 'phiên', term: 'Session' },
  ])
})

test('the shipped glossary lists every N4 term and only well-formed entries', () => {
  const glossary = JSON.parse(
    readFileSync(new URL('../../../scripts/i18n-glossary.json', import.meta.url), 'utf8'),
  )
  const terms = glossary.terms.map((t) => t.term)
  for (const term of [
    'Session', 'Skill', 'Rule', 'Command', 'Agent', 'Hook', 'MCP', 'Prompt', 'Token',
    'Context', 'Model', 'Engine', 'Effort', 'Quote', 'Fork', 'Rewind', 'Steer', 'Queue',
    'Worktree', 'Branch', 'Commit', 'PR', 'Issue', 'Conductor', 'Project',
  ]) {
    assert.ok(terms.includes(term), `missing term ${term}`)
  }
  for (const t of glossary.terms) assert.ok(Array.isArray(t.banned), `${t.term}.banned`)
  for (const a of glossary.allow) {
    assert.ok(a.key && a.phrase && a.reason, `allow entry needs key, phrase, reason: ${JSON.stringify(a)}`)
  }
  assert.deepEqual(findBannedTerms('phiên bản mới của dự án', glossary, 'x.y'), [
    { word: 'dự án', term: 'Project' },
  ])
  for (const e of glossary.english) assert.ok(e.word && e.use, `english entry needs word, use: ${JSON.stringify(e)}`)
  assert.deepEqual(findEnglishWords('History ({n})', glossary, 'run.archive.tabHistory'), [
    { word: 'History', use: 'Lịch sử' },
  ])
  for (const e of glossary.spelling) {
    assert.ok(e.word && e.use && e.word !== e.use, `spelling entry needs word, use: ${JSON.stringify(e)}`)
  }
  assert.deepEqual(findMisspellings('Hủy', glossary), [{ word: 'Hủy', use: 'Huỷ' }])
})

const ENGLISH = {
  english: [
    { word: 'History', use: 'Lịch sử' },
    { word: 'Copy', use: 'Sao chép' },
    { word: 'Login', use: 'Đăng nhập' },
    { word: 'Calendar', use: 'Lịch', ignore: ['Google Calendar'] },
  ],
  allow: [{ key: 'cloudAccounts.azure.intro', phrase: 'az login', reason: 'CLI command' }],
}

const findEn = (message, key = 'run.title') => findEnglishWords(message, ENGLISH, key)

test('reports an English UI word with the Vietnamese to use, any case', () => {
  assert.deepEqual(findEn('History ({n})'), [{ word: 'History', use: 'Lịch sử' }])
  assert.deepEqual(findEn('Đã copy'), [{ word: 'copy', use: 'Sao chép' }])
  assert.deepEqual(findEn('Lịch sử ({n}) · Sao chép'), [])
})

test('skips code, placeholders and words glued to paths, flags or scopes', () => {
  assert.deepEqual(findEn('Chạy `copy` rồi mở {history}'), [])
  assert.deepEqual(findEn('Cần quyền channels:history và ~/.copy/x, cờ --login'), [])
  assert.deepEqual(findEn('Copylink và historyX'), [])
})

test('an ignore phrase keeps a product name as it is', () => {
  assert.deepEqual(findEn('Mở trong Google Calendar'), [])
  assert.deepEqual(findEn('Mở Calendar'), [{ word: 'Calendar', use: 'Lịch' }])
})

test('an allow entry exempts its phrase only in its own key', () => {
  const message = 'Chạy az login, rồi Login lại'
  assert.deepEqual(findEn(message, 'cloudAccounts.azure.intro'), [{ word: 'Login', use: 'Đăng nhập' }])
  assert.deepEqual(findEn(message, 'cloudAccounts.aws.intro'), [
    { word: 'login', use: 'Đăng nhập' },
    { word: 'Login', use: 'Đăng nhập' },
  ])
})

const SPELLING = {
  spelling: [
    { word: 'hủy', use: 'huỷ' },
    { word: 'xóa', use: 'xoá' },
  ],
}

const findSp = (message) => findMisspellings(message, SPELLING)

test('reports an old spelling with the agreed form in the same case', () => {
  assert.deepEqual(findSp('Xóa'), [{ word: 'Xóa', use: 'Xoá' }])
  assert.deepEqual(findSp('Đã xóa'), [{ word: 'xóa', use: 'xoá' }])
  assert.deepEqual(findSp('HỦY'), [{ word: 'HỦY', use: 'HUỶ' }])
})

test('the agreed spelling itself is fine', () => {
  assert.deepEqual(findSp('Huỷ'), [])
  assert.deepEqual(findSp('xoá hết'), [])
})

test('only whole words count', () => {
  assert.deepEqual(findSp('thủy'), [])
  assert.deepEqual(findSp('Thủy điện'), [])
  assert.deepEqual(findSp('Đã hủy.'), [{ word: 'hủy', use: 'huỷ' }])
})

test('decomposed (NFD) text matches like composed text', () => {
  assert.deepEqual(findSp('Xóa'.normalize('NFD')), [{ word: 'Xóa', use: 'Xoá' }])
})
