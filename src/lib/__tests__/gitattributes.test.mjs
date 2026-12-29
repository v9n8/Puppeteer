// The root .gitattributes pins every text file to LF on every OS, so tests that cut
// source text on "\n" behave the same on a Windows checkout (core.autocrlf), and
// signature fixtures / migrations keep their bytes. Run:
// node --test src/lib/__tests__/gitattributes.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync } from 'node:fs'
import { dirname, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const root = resolve(dirname(fileURLToPath(import.meta.url)), '../../..')

// `git check-attr` reads the attribute files straight from the tree, so it works on a
// shallow CI clone. Output lines are `<path>: <attr>: <value>`.
function attr(name, ...paths) {
  const out = execFileSync('git', ['check-attr', name, '--', ...paths], { cwd: root, encoding: 'utf8' })
  return out
    .trim()
    .split('\n')
    .map((line) => {
      const [, , value] = line.split(': ')
      return value
    })
}

test('root .gitattributes pins text files to LF', () => {
  const text = readFileSync(resolve(root, '.gitattributes'), 'utf8')
  assert.match(text, /^\* text=auto eol=lf$/m)
})

test('source files resolve to eol=lf', () => {
  assert.deepEqual(attr('eol', 'src-tauri/src/lib.rs'), ['lf'])
})

test('the nested sidecar-proxy rule keeps the .cmd shims CRLF', () => {
  assert.deepEqual(attr('eol', 'sidecar-proxy/ssh.cmd'), ['crlf'])
})

test('binary assets are marked binary', () => {
  assert.deepEqual(
    attr('binary', 'src-tauri/icons/128x128.png', 'src/assets/fonts/BeVietnamPro-latin-400.woff2'),
    ['set', 'set'],
  )
})

test('signature fixtures stay LF (a CRLF checkout would break the signature)', () => {
  assert.deepEqual(
    attr(
      'eol',
      'src/lib/__tests__/fixtures/release-manifest/assets-per-arch/Puppeteer_aarch64.app.tar.gz.sig',
    ),
    ['lf'],
  )
})
