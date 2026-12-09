// A Slack file with an executable extension is never handed to the OS opener:
// it is shown in its folder instead. See lib/slackFileOpen.ts.
// Run: node --test src/lib/__tests__/slackFileOpen.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { slackFileAction } from '../slackFileOpen.ts'

const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8')

const file = (over) => ({
  downloadStatus: 'done',
  filePath: '/data/f/a.pdf',
  permalink: 'https://slack.example/f',
  isRisky: false,
  ...over,
})

test('downloaded files open unless risky', () => {
  assert.equal(slackFileAction(file({})), 'open')
  assert.equal(slackFileAction(file({ isRisky: true, filePath: '/data/f/run.command' })), 'reveal')
})

test('files not downloaded fall back to the permalink', () => {
  assert.equal(slackFileAction(file({ downloadStatus: 'error', filePath: null })), 'permalink')
  assert.equal(slackFileAction(file({ downloadStatus: 'pending', filePath: null, isRisky: true })), 'permalink')
  assert.equal(slackFileAction(file({ downloadStatus: 'done', filePath: null })), 'permalink')
  assert.equal(slackFileAction(file({ downloadStatus: 'error', filePath: null, permalink: null })), 'none')
})

test('every Slack open site goes through slackFileAction and the backend command', () => {
  for (const sfc of ['SlackMessageFiles.vue', 'SlackThreadPane.vue', 'SlackImageLightbox.vue']) {
    const src = read(`../../components/slack/${sfc}`)
    assert.match(src, /slackFileAction\(/, sfc)
    assert.match(src, /revealItemInDir\(/, sfc)
    // The webview's openPath is denied on Slack downloads: opening goes by record id.
    assert.ok(!src.includes('openPath'), `${sfc}: openPath`)
    const calls = src.split('openSlackFile(').length - 1
    assert.equal(calls, 1, `${sfc}: openSlackFile calls`)
    assert.match(src, /=== 'open'\)?[^]{0,200}openSlackFile\((f|file)\.id\)/, sfc)
  }
})

test('the store opens a Slack file by record id only', () => {
  const src = read('../../stores/slackThreads.ts')
  assert.match(src, /export function openSlackFile\(id: string\)[^]{0,120}invoke<void>\('open_slack_file', \{ id \}\)/)
})
