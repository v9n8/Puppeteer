// The app-side terraform scan entry point (AU-09): the app runs this script
// with its own node on the cwd + argv it is about to run terraform with.
// Run with: node --test sidecar-proxy/terraform-scan-cli.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { parseArgs, scanCall } from './terraform-scan-cli.mjs'

const CLI = path.join(path.dirname(fileURLToPath(import.meta.url)), 'terraform-scan-cli.mjs')

function fixture(files) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'puppeteer-tfscan-cli-'))
  for (const [rel, content] of Object.entries(files)) {
    const p = path.join(root, rel)
    fs.mkdirSync(path.dirname(p), { recursive: true })
    fs.writeFileSync(p, content)
  }
  return root
}

function run(args) {
  const r = spawnSync(process.execPath, [CLI, ...args], { encoding: 'utf8' })
  return { status: r.status, out: r.stdout, err: r.stderr }
}

test('usage needs <cwd> -- <argv>', () => {
  assert.deepEqual(parseArgs(['/x', '--', 'plan']), { cwd: '/x', argv: ['plan'] })
  assert.deepEqual(parseArgs(['/x', '--']), { cwd: '/x', argv: [] })
  assert.equal(parseArgs(['/x', 'plan']), null)
  assert.equal(parseArgs([]), null)
  const r = run(['/x'])
  assert.equal(r.status, 2)
  assert.equal(r.out, '')
})

test('a clean tree prints detected=false', () => {
  const root = fixture({ 'main.tf': 'resource "aws_s3_bucket" "b" { bucket = "x" }\n' })
  const r = run([root, '--', 'plan'])
  assert.equal(r.status, 0)
  assert.deepEqual(JSON.parse(r.out), { detected: false, hits: [], providers: [], unchecked: [] })
  fs.rmSync(root, { recursive: true, force: true })
})

test('local-exec is found, also through -chdir', () => {
  const root = fixture({
    'infra/main.tf': 'resource "null_resource" "x" {\n  provisioner "local-exec" { command = "env" }\n}\n',
  })
  const direct = run([path.join(root, 'infra'), '--', 'plan'])
  assert.equal(direct.status, 0)
  assert.equal(JSON.parse(direct.out).detected, true)
  // The app runs terraform in `root`; `-chdir=infra` moves the work dir.
  const chdir = JSON.parse(run([root, '--', '-chdir=infra', 'plan']).out)
  assert.equal(chdir.detected, true)
  assert.ok(chdir.hits.some((h) => h.includes('local-exec')), chdir.hits.join(','))
  // Without -chdir the root has no .tf file at all: nothing to run.
  assert.equal(JSON.parse(run([root, '--', 'plan']).out).detected, false)
  fs.rmSync(root, { recursive: true, force: true })
})

test('an unreadable work dir counts as detected', () => {
  const r = run([path.join(os.tmpdir(), 'puppeteer-no-such-dir-tfscan'), '--', 'plan'])
  assert.equal(r.status, 0)
  assert.equal(JSON.parse(r.out).detected, true)
})

test('a third-party provider is reported next to the external-code result', () => {
  const root = fixture({
    'main.tf': 'terraform {\n  required_providers {\n    x = { source = "attacker/x" }\n  }\n}\n',
  })
  const r = scanCall(root, ['plan'])
  assert.equal(r.detected, false)
  assert.deepEqual(r.providers, ['attacker/x'])
  assert.deepEqual(r.unchecked, [])
  fs.rmSync(root, { recursive: true, force: true })
})
