// The web controller keeps its reconnect secret in localStorage, so its page is
// locked to same-origin scripts by a CSP <meta>. The relay's nginx example and the
// Docker Caddyfile send the same policy as a header (plus frame-ancestors, which a
// <meta> cannot set). This test pins them so none is loosened or drifts from the others.
// Run: node --test src/lib/__tests__/controllerCsp.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { existsSync, readFileSync } from 'node:fs'

const read = (rel) => readFileSync(new URL(rel, import.meta.url), 'utf8')

const EXPECTED = {
  'default-src': ["'self'"],
  'script-src': ["'self'", "'wasm-unsafe-eval'"],
  'style-src': ["'self'", "'unsafe-inline'"],
  'img-src': ["'self'", 'data:', 'blob:', 'https:'],
  'font-src': ["'self'", 'data:'],
  'connect-src': ["'self'", 'wss:', 'https:', 'ws://localhost:*', 'ws://127.0.0.1:*'],
  'worker-src': ["'self'"],
  'manifest-src': ["'self'"],
  'object-src': ["'none'"],
  'base-uri': ["'self'"],
  'form-action': ["'none'"],
}

// Directive → sources. Whitespace (incl. CRLF from a Windows checkout) is collapsed first.
function parsePolicy(policy) {
  const map = {}
  for (const part of policy.replace(/\s+/g, ' ').split(';')) {
    const [name, ...sources] = part.trim().split(' ')
    if (name) map[name] = sources
  }
  return map
}

function metaPolicy(html) {
  const found = [...html.matchAll(/<meta\s+http-equiv="Content-Security-Policy"\s+content="([^"]+)"/g)]
  assert.equal(found.length, 1, 'exactly one CSP <meta>')
  return parsePolicy(found[0][1])
}

test('parsePolicy ignores CRLF and extra spaces', () => {
  const messy = "default-src  'self';\r\n  script-src 'self'\r\n 'wasm-unsafe-eval' ;"
  assert.deepEqual(parsePolicy(messy), {
    'default-src': ["'self'"],
    'script-src': ["'self'", "'wasm-unsafe-eval'"],
  })
})

test('controller.html CSP allows only same-origin scripts', () => {
  const policy = metaPolicy(read('../../../controller.html'))
  assert.deepEqual(policy['script-src'], ["'self'", "'wasm-unsafe-eval'"])
  for (const [name, sources] of Object.entries(policy)) {
    assert.ok(!sources.includes("'unsafe-eval'"), `${name} must not allow 'unsafe-eval'`)
  }
  assert.deepEqual(policy['object-src'], ["'none'"])
  assert.deepEqual(policy['base-uri'], ["'self'"])
  assert.deepEqual(policy['form-action'], ["'none'"])
  assert.deepEqual(policy, EXPECTED)
})

test('nginx example sends the same CSP plus the header-only directives', () => {
  const conf = read('../../../relay/deploy/nginx-relay.conf.example').replace(/\r\n/g, '\n')
  const found = [...conf.matchAll(/^\s*add_header Content-Security-Policy "([^"]+)" always;/gm)]
  assert.equal(found.length, 1, 'exactly one CSP add_header with `always`')
  const { 'frame-ancestors': frameAncestors, ...rest } = parsePolicy(found[0][1])
  assert.deepEqual(frameAncestors, ["'none'"])
  assert.deepEqual(rest, metaPolicy(read('../../../controller.html')))
  assert.match(conf, /^\s*add_header X-Content-Type-Options nosniff always;/m)
  assert.match(conf, /^\s*add_header Referrer-Policy no-referrer always;/m)
  // No SPA fallback: a missing asset must be a 404, not controller.html served as 200.
  assert.match(conf, /^\s*try_files \$uri =404;/m)
  const ws = conf.match(/location \/ws \{[^}]*\}/)
  assert.ok(ws, 'location /ws is kept')
  assert.match(ws[0], /proxy_pass http:\/\/127\.0\.0\.1:8787;/)
})

test('Caddyfile sends the same CSP and headers as the nginx example', () => {
  const conf = read('../../../relay/deploy/docker/Caddyfile').replace(/\r\n/g, '\n')
  const found = [...conf.matchAll(/^\s*header Content-Security-Policy "([^"]+)"$/gm)]
  assert.equal(found.length, 1, 'exactly one CSP header')
  const { 'frame-ancestors': frameAncestors, ...rest } = parsePolicy(found[0][1])
  assert.deepEqual(frameAncestors, ["'none'"])
  assert.deepEqual(rest, metaPolicy(read('../../../controller.html')))
  assert.match(conf, /^\s*header X-Content-Type-Options nosniff$/m)
  assert.match(conf, /^\s*header Referrer-Policy no-referrer$/m)
  // No SPA fallback: a missing asset must be a 404, not controller.html served as 200.
  assert.doesNotMatch(conf, /try_files/)
  const ws = conf.match(/handle \/ws\*? \{[\s\S]*?\n\t\}/)
  assert.ok(ws, 'handle /ws is kept')
  assert.match(ws[0], /reverse_proxy relay:8787/)
})

const built = new URL('../../../dist/controller.html', import.meta.url)

test('built controller.html keeps the CSP and has no inline script', (t) => {
  if (!existsSync(built)) return t.skip('dist/controller.html not built (run pnpm build:vite)')
  const html = readFileSync(built, 'utf8')
  assert.deepEqual(metaPolicy(html), EXPECTED)
  const scripts = [...html.matchAll(/<script\b[^>]*>/g)].map((m) => m[0])
  assert.ok(scripts.length > 0, 'the page loads its bundle')
  for (const tag of scripts) assert.match(tag, /\ssrc=/, `inline script is blocked by the CSP: ${tag}`)
})
