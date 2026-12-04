// The app webviews run a strict content security policy (src-tauri/tauri.conf.json
// `app.security.csp`): if a markdown, a Mermaid diagram or a previewed page ever
// slips script into the app, it must not run, and the page must not load images
// from anywhere on the web. Pinned here so a later edit cannot quietly widen it.
// Run: node --test src/lib/__tests__/csp.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { relayWsUrl } from '../remoteLogin.ts'

const read = (rel) => readFileSync(new URL(`../../../${rel}`, import.meta.url), 'utf8')
const security = JSON.parse(read('src-tauri/tauri.conf.json')).app.security
const csp = security.csp

// The custom protocol of remote-desktop windows (`rdfile://localhost/...`);
// read from the Rust constant so renaming it breaks this test.
const rdfile = read('src-tauri/src/remote/file_proxy.rs').match(/pub const SCHEME: &str = "([a-z]+)";/)?.[1]
const LOCAL_SCHEMES = ['asset', rdfile]

test('the policy is a map of directive to source list', () => {
  assert.ok(csp && typeof csp === 'object' && !Array.isArray(csp), `csp is ${JSON.stringify(csp)}`)
  for (const [name, sources] of Object.entries(csp)) {
    assert.ok(Array.isArray(sources) && sources.length > 0, name)
  }
  assert.ok(rdfile, 'SCHEME not found in remote/file_proxy.rs')
})

test('scripts load only from the app bundle (WASM compile allowed, no eval, no inline)', () => {
  assert.deepEqual(csp['default-src'], ["'self'"])
  assert.ok(csp['script-src'].includes("'self'"))
  for (const bad of ["'unsafe-inline'", "'unsafe-eval'", '*', 'https:', 'http:', 'data:', 'blob:']) {
    assert.ok(!csp['script-src'].includes(bad), `script-src has ${bad}`)
  }
  for (const [name, sources] of Object.entries(csp)) {
    assert.ok(!sources.includes("'unsafe-eval'"), `${name} has 'unsafe-eval'`)
  }
})

test('no plugin objects, no base or form retargeting', () => {
  assert.deepEqual(csp['object-src'], ["'none'"])
  assert.ok(csp['base-uri'].includes("'self'"))
  assert.deepEqual(csp['form-action'], ["'none'"])
})

test('images come from the app, local files and named hosts only, never any web page', () => {
  const img = csp['img-src']
  for (const bad of ['https:', 'http:', '*', 'blob:']) assert.ok(!img.includes(bad), `img-src has ${bad}`)
  for (const src of img) assert.ok(!src.includes('*'), `img-src wildcard ${src}`)
  assert.ok(img.includes("'self'") && img.includes('data:'))
})

test('local files load over asset: and rdfile: wherever the app shows them', () => {
  for (const directive of ['img-src', 'media-src', 'connect-src', 'frame-src']) {
    for (const scheme of LOCAL_SCHEMES) {
      assert.ok(csp[directive].includes(`${scheme}:`), `${directive} lacks ${scheme}:`)
      assert.ok(csp[directive].includes(`http://${scheme}.localhost`), `${directive} lacks http://${scheme}.localhost`)
    }
  }
})

test('IPC and the pdf.js worker stay reachable', () => {
  assert.ok(csp['connect-src'].includes('ipc:'))
  assert.ok(csp['connect-src'].includes('http://ipc.localhost'))
  assert.ok(csp['worker-src'].includes("'self'"))
})

// Remote-desktop windows load the same page (`index.html?remote=1`) and open the
// relay WebSocket from the webview (login and sessions). Why a bare `wss:`:
// - the relay is self-hosted and its URL is free text in Settings, so there is no
//   fixed relay domain to name here;
// - Tauri's CSP is fixed at build time for every window; a per-window policy built
//   from the configured relay would need the window to be built in Rust (the app
//   windows, the remote-desktop one included, are made from JS with
//   `new WebviewWindow`; only the hidden bridge webview is built in Rust).
// Residual risk: a script that ever runs in an app window (a script-src bypass) can
// send data to any wss:// host. script-src stays 'self' with no inline / eval, and
// every other connect-src scheme (plain ws:, http:, https:, *) stays closed, both
// pinned here; the CSP does not stop such a script navigating away, though.
// The HTML preview iframe (asset:) is not under this policy at all.
// A loopback `ws://` relay is accepted by the backend but blocked in the built app
// by design (dev only). Revisit if an official relay domain exists or the
// remote-desktop window moves to a Rust builder.
test('the relay WebSocket is reachable over wss: only', () => {
  const connect = csp['connect-src']
  assert.ok(connect.includes('wss:'), 'connect-src lacks wss:')
  for (const bad of ['ws:', '*', 'https:', 'http:']) assert.ok(!connect.includes(bad), `connect-src has ${bad}`)
  for (const src of connect) assert.ok(!src.startsWith('ws://'), `connect-src has ${src}`)
})

test('every relay URL the backend accepts is reachable from the remote-desktop window', () => {
  const connect = csp['connect-src']
  // Must match the accepted forms in src-tauri/src/remote/mod.rs check_relay_url tests.
  for (const configured of ['wss://relay.example.com/ws', 'WSS://relay.example.com:8443/ws']) {
    const scheme = new URL(relayWsUrl(configured)).protocol
    assert.equal(scheme, 'wss:', configured)
    assert.ok(connect.includes(scheme), `connect-src blocks ${configured}`)
  }
  // The loopback dev relay stays blocked in the built app (see above).
  const loopback = new URL(relayWsUrl('ws://localhost:8080/ws')).protocol
  assert.equal(loopback, 'ws:')
  assert.ok(!connect.includes(loopback), 'connect-src allows ws:')
})

test('Tauri keeps its CSP handling on', () => {
  assert.ok(!security.dangerousDisableAssetCspModification)
})

// Tauri adds a nonce to `style-src` / `script-src` when the HTML it serves holds
// an inline <style> / <script>; a nonce makes browsers ignore 'unsafe-inline',
// which the app's `style=` attributes and Mermaid's SVG styles rely on.
test('the pages Tauri serves hold no inline script or style', () => {
  for (const page of ['index.html', 'bridge.html']) {
    const html = read(page)
    assert.ok(!/<style\b/i.test(html), `${page} has <style>`)
    for (const tag of html.match(/<script\b[^>]*>/gi) ?? []) {
      assert.ok(/\ssrc=/.test(tag), `${page} has inline ${tag}`)
    }
  }
})

// The asset: protocol reads files by path. Static scope = the temp dirs; the
// data root's media folders (app data or ~/.puppeteer*, chosen at startup)
// and project folders are added at runtime (src-tauri/src/asset_scope.rs),
// never the whole disk, HOME or the data root itself (data.db, account folders).
test('asset: serves only temp folders from the static scope', () => {
  const scope = security.assetProtocol.scope
  assert.ok(scope && !Array.isArray(scope), `scope is ${JSON.stringify(scope)}`)
  assert.deepEqual(scope.allow, ['$TEMP/**', '/tmp/**', '/var/tmp/**'])
  for (const entry of scope.allow) {
    assert.ok(!/^(\*\*|\$HOME|\$APPDATA\/\*\*|\/\*\*)/.test(entry), entry)
  }
  // Dotfiles (`.ssh`, `.env`, `.git`) stay refused.
  assert.notEqual(scope.requireLiteralLeadingDot, false)
})

// Run folders hold each session's stream log and MCP result copies: never
// allowed statically. Only `runs/<run id>/images/` is allowed, at runtime and
// folder by folder; the deny is a backstop should a whole run folder ever be
// allowed (it cannot match under a dot folder, hence the runtime rule). One
// entry per name a runs folder sits under: a project's `.puppeteer`, or a home
// root (`~/.puppeteer` is matched by the first, `~/.puppeteer-dev` needs its own).
test('run folders are never served from the static scope', () => {
  const scope = security.assetProtocol.scope
  for (const entry of scope.allow) {
    assert.ok(!entry.includes('.puppeteer'), entry)
  }
  assert.deepEqual(scope.deny, ['**/.puppeteer/runs/*/mcp-results/**', '**/.puppeteer-dev/runs/*/mcp-results/**'])
})

// "Open Logs Folder", "Reveal in Finder" and opening an export reach files of
// the data root. A scope's `*` does not match a leading-dot folder, so the
// home roots are named beside `$HOME/**`, in both opener permissions.
test('the opener reaches HOME and both home roots', () => {
  const capability = JSON.parse(read('src-tauri/capabilities/default.json'))
  for (const id of ['opener:allow-open-path', 'opener:allow-reveal-item-in-dir']) {
    const entry = capability.permissions.find((p) => typeof p === 'object' && p.identifier === id)
    assert.ok(entry, id)
    assert.deepEqual(entry.allow.map((a) => a.path), ['$HOME/**', '$HOME/.puppeteer/**', '$HOME/.puppeteer-dev/**'], id)
  }
})

// Tauri never adds its CSP in `pnpm dev` (the webview loads the Vite server
// directly), so Vite sends the same policy, report-only, built from the conf.
test('the dev server reports the same policy without enforcing it', () => {
  const vite = read('vite.config.ts')
  assert.ok(vite.includes("'Content-Security-Policy-Report-Only'"))
  assert.ok(!/'Content-Security-Policy'\s*:/.test(vite), 'vite enforces a CSP')
  assert.ok(vite.includes('./src-tauri/tauri.conf.json'))
})
