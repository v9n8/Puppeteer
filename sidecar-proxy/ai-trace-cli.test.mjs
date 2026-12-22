// The app-side AI-trace check: the ship dialog (commit / PR text) runs this CLI
// with its own node and refuses on any failure.
// Every trace string lives in these fixtures only, never in a real commit.
// Run with: node --test sidecar-proxy/ai-trace-cli.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { handle } from './ai-trace-cli.mjs'

const CLI = path.join(path.dirname(fileURLToPath(import.meta.url)), 'ai-trace-cli.mjs')

function run(input) {
  const r = spawnSync(process.execPath, [CLI], { input, encoding: 'utf8' })
  return { status: r.status, out: r.stdout, err: r.stderr }
}

test('find reports the traced lines of every text', () => {
  const r = run(
    JSON.stringify({
      op: 'find',
      texts: {
        message: 'feat(x): add the thing\n\nCo-Authored-By: Claude <noreply@anthropic.com>\n',
        body: 'Summary\r\n\r\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\r\n',
        title: 'feat(x): fix the Claude sidecar',
      },
    }),
  )
  assert.equal(r.status, 0)
  const out = JSON.parse(r.out)
  assert.deepEqual(out.hits.message, [{ line: 3, text: 'Co-Authored-By: Claude <noreply@anthropic.com>' }])
  assert.deepEqual(out.hits.body, [
    { line: 3, text: '🤖 Generated with [Claude Code](https://claude.com/claude-code)' },
  ])
  assert.deepEqual(out.hits.title, [])
})

test('strip removes trailer lines and reports a traced subject', () => {
  const clean = handle({ op: 'strip', text: 'fix: a\n\nbody\n\nCo-Authored-By: Claude <noreply@anthropic.com>\n' })
  assert.equal(clean.text, 'fix: a\n\nbody\n')
  assert.equal(clean.subjectTrace, null)
  assert.equal(clean.removed.length, 1)
  const traced = handle({ op: 'strip', text: 'Generated with Claude Code\n\nbody\n' })
  assert.equal(traced.subjectTrace, 'Generated with Claude Code')
})

test('bad input exits 2 with no output', () => {
  for (const input of ['not json', '{"op":"nope"}', '{"op":"find","texts":{"a":1}}', '{"op":"strip"}', '[]']) {
    const r = run(input)
    assert.equal(r.status, 2, input)
    assert.equal(r.out, '', input)
  }
})
