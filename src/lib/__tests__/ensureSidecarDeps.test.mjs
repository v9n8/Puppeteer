// scripts/ensure-sidecar-deps.mjs is Tauri's beforeBundleCommand on every OS. It must check the
// Claude CLI of the target architecture (TAURI_ENV_ARCH), not the build machine's, and never let
// `npm ci` reinstall the host CLI when bundling another architecture.
// Run: node --test src/lib/__tests__/ensureSidecarDeps.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import { chmodSync, copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { nativeCliPath, targetCpu } from '../../../scripts/ensure-sidecar-deps.mjs'

const SCRIPT = fileURLToPath(new URL('../../../scripts/ensure-sidecar-deps.mjs', import.meta.url))

test('the CLI path per OS and target architecture', () => {
  const cases = [
    ['win32', 'x86_64', 'claude-agent-sdk-win32-x64/claude.exe'],
    ['linux', 'x86_64', 'claude-agent-sdk-linux-x64/claude'],
    ['darwin', 'aarch64', 'claude-agent-sdk-darwin-arm64/claude'],
    ['darwin', 'x86_64', 'claude-agent-sdk-darwin-x64/claude'],
  ]
  for (const [platform, arch, want] of cases) {
    assert.equal(nativeCliPath(platform, targetCpu(arch, 'arm64')), want, `${platform} ${arch}`)
  }
})

test('no TAURI_ENV_ARCH keeps the host architecture; an unknown one is refused', () => {
  assert.equal(targetCpu(undefined, 'arm64'), 'arm64')
  assert.equal(targetCpu('', 'x64'), 'x64')
  assert.throws(() => targetCpu('universal', 'arm64'), /unsupported target arch 'universal'/)
})

// Dry run: the script copied next to a fake sidecar, with a fake `npm` first on PATH that
// records its arguments. Archs are picked relative to this machine, so the test holds on an
// arm64 Mac and on the x64 CI runner alike.
const HOST_TAURI = process.arch === 'arm64' ? 'aarch64' : 'x86_64'
const OTHER_TAURI = process.arch === 'arm64' ? 'x86_64' : 'aarch64'
const OTHER_CPU = process.arch === 'arm64' ? 'x64' : 'arm64'
const cliDir = (cpu) => `claude-agent-sdk-${process.platform}-${cpu}`

function dryRun(t, { clis, tauriArch }) {
  const dir = mkdtempSync(join(tmpdir(), 'ensure-sidecar-'))
  t.after(() => rmSync(dir, { recursive: true, force: true }))
  mkdirSync(join(dir, 'scripts'))
  copyFileSync(SCRIPT, join(dir, 'scripts/ensure-sidecar-deps.mjs'))
  const scope = join(dir, 'sidecar/node_modules/@anthropic-ai')
  mkdirSync(join(scope, 'claude-agent-sdk'), { recursive: true })
  writeFileSync(join(scope, 'claude-agent-sdk/package.json'), '{}')
  for (const cpu of clis) {
    mkdirSync(join(scope, cliDir(cpu)))
    writeFileSync(join(scope, cliDir(cpu), process.platform === 'win32' ? 'claude.exe' : 'claude'), '')
  }
  const marker = join(dir, 'npm-called')
  mkdirSync(join(dir, 'bin'))
  writeFileSync(join(dir, 'bin/npm'), `#!/bin/sh\necho "$@" > '${marker}'\n`)
  chmodSync(join(dir, 'bin/npm'), 0o755)
  const env = { ...process.env, PATH: `${join(dir, 'bin')}:${process.env.PATH}` }
  delete env.TAURI_ENV_ARCH
  if (tauriArch !== undefined) env.TAURI_ENV_ARCH = tauriArch
  const res = spawnSync(process.execPath, [join(dir, 'scripts/ensure-sidecar-deps.mjs')], { env, encoding: 'utf8' })
  return { ...res, npm: existsSync(marker) ? readFileSync(marker, 'utf8').trim() : null }
}

test('another target arch with only the host CLI fails naming the missing CLI, without npm', (t) => {
  const res = dryRun(t, { clis: [process.arch], tauriArch: OTHER_TAURI })
  assert.equal(res.status, 1, res.stdout + res.stderr)
  assert.match(res.stderr, new RegExp(`missing .*${cliDir(OTHER_CPU)}`))
  assert.equal(res.npm, null, 'npm must not run: it would install the host CLI')
})

test('another target arch with its CLI present passes', (t) => {
  const res = dryRun(t, { clis: [OTHER_CPU], tauriArch: OTHER_TAURI })
  assert.equal(res.status, 0, res.stdout + res.stderr)
  assert.match(res.stdout, /sidecar dependencies OK/)
  assert.equal(res.npm, null)
})

test('no TAURI_ENV_ARCH (dev machine) with the CLI present passes as before', (t) => {
  const res = dryRun(t, { clis: [process.arch], tauriArch: undefined })
  assert.equal(res.status, 0, res.stdout + res.stderr)
  assert.equal(res.npm, null)
})

test('a missing host CLI still runs npm ci --omit=dev --ignore-scripts, with or without TAURI_ENV_ARCH', (t) => {
  for (const tauriArch of [undefined, HOST_TAURI]) {
    const res = dryRun(t, { clis: [], tauriArch })
    assert.equal(res.npm, 'ci --omit=dev --ignore-scripts', String(tauriArch))
    // The fake npm installs nothing, so the re-check fails as it does today.
    assert.equal(res.status, 1, String(tauriArch))
    assert.match(res.stderr, /still missing/)
  }
})
