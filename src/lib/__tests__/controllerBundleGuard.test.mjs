// Unit tests for scripts/controller-bundle-guard.mjs (Tauri code reaching controller.html).
// Run: node --test src/lib/__tests__/controllerBundleGuard.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import {
  checkControllerBundle,
  controllerBundleGuard,
  normalizeModuleId,
} from '../../../scripts/controller-bundle-guard.mjs'

const POSIX = '/repo'
const WIN = 'C:\\repo'

function chunk(fileName, moduleIds, { entry = null, imports = [], dynamicImports = [], size = 100, css = [] } = {}) {
  return {
    type: 'chunk',
    fileName,
    isEntry: !!entry,
    facadeModuleId: entry,
    imports,
    dynamicImports,
    modules: Object.fromEntries(moduleIds.map((id) => [id, {}])),
    code: 'x'.repeat(size),
    viteMetadata: { importedCss: new Set(css), importedAssets: new Set() },
  }
}

function cssAsset(fileName, size) {
  return { type: 'asset', fileName, source: 'y'.repeat(size) }
}

function bundle(...chunks) {
  return Object.fromEntries(chunks.map((c) => [c.fileName, c]))
}

// A controller entry that lazily loads `lazy.js`, which holds `leakId`.
function leakBundle(leakId, root = POSIX) {
  return bundle(
    chunk('controller.js', [`${root}/src/controller/main.ts`], { entry: `${root}/controller.html`, dynamicImports: ['lazy.js'] }),
    chunk('lazy.js', [leakId]),
  )
}

function fakeContext() {
  const calls = { warn: [], error: [], info: [] }
  return {
    calls,
    warn: (msg) => calls.warn.push(msg),
    info: (msg) => calls.info.push(msg),
    error: (msg) => {
      calls.error.push(msg)
      throw new Error(msg)
    },
  }
}

test('a clean controller graph has no violations and sizes only static imports', () => {
  const b = bundle(
    chunk('controller.js', [`${POSIX}/src/controller/main.ts`], { entry: `${POSIX}/controller.html`, imports: ['vue.js'], dynamicImports: ['desktop.js'] }),
    chunk('vue.js', [`${POSIX}/node_modules/vue/index.js`], { size: 50 }),
    chunk('desktop.js', [`${POSIX}/src/controller/desktop/DesktopApp.vue`], { size: 1000 }),
    chunk('main.js', [`${POSIX}/src/main.ts`, `${POSIX}/node_modules/@tauri-apps/api/core.js`], { entry: `${POSIX}/index.html` }),
  )
  const { violations, initialBytes, initialChunks, found } = checkControllerBundle(b)
  assert.equal(found, true)
  assert.deepEqual(violations, [])
  assert.equal(initialBytes, 150)
  assert.deepEqual(initialChunks.map((c) => c.fileName).sort(), ['controller.js', 'vue.js'])
})

test('@tauri-apps behind a dynamic import is caught', () => {
  const { violations } = checkControllerBundle(leakBundle(`${POSIX}/node_modules/@tauri-apps/api/event.js`))
  assert.equal(violations.length, 1)
  assert.equal(violations[0].chunk, 'lazy.js')
  assert.equal(violations[0].module, '/repo/node_modules/@tauri-apps/api/event.js')
  assert.equal(violations[0].why, 'Tauri API')
})

test('the pnpm store path of @tauri-apps is caught', () => {
  const ids = [
    `${POSIX}/node_modules/.pnpm/@tauri-apps+api@2.5.0/node_modules/@tauri-apps/api/core.js`,
    `${POSIX}/node_modules/.pnpm/@tauri-apps+plugin-dialog@2.2.0/dist/index.js`,
  ]
  for (const id of ids) assert.equal(checkControllerBundle(leakBundle(id)).violations.length, 1, id)
})

test('src/lib/tauri.ts is caught', () => {
  assert.equal(checkControllerBundle(leakBundle(`${POSIX}/src/lib/tauri.ts`)).violations.length, 1)
})

test('the desktop i18n entry (every namespace) is caught, POSIX and Windows ids', () => {
  const posix = checkControllerBundle(leakBundle(`${POSIX}/src/i18n/index.ts`)).violations
  assert.equal(posix.length, 1)
  assert.equal(posix[0].why, 'desktop i18n (every namespace)')
  assert.equal(checkControllerBundle(leakBundle(`${WIN}\\src\\i18n\\index.ts`, 'c:\\repo')).violations.length, 1)
})

test('look-alike paths are not caught', () => {
  const ids = [
    `${POSIX}/src/lib/tauriEvents.ts`,
    `${POSIX}/src/lib/ipcHelpers.ts`,
    `${POSIX}/node_modules/tauri-apps-like/index.js`,
    // The controller's own i18n and the shared instance stay allowed.
    `${POSIX}/src/i18n/core.ts`,
    `${POSIX}/src/i18n/controller.ts`,
  ]
  for (const id of ids) {
    assert.deepEqual(checkControllerBundle(leakBundle(id)).violations, [], id)
  }
})

test('Windows ids (backslash or forward slash, any drive case) are caught like POSIX ids', () => {
  const ids = [
    `${WIN}\\node_modules\\.pnpm\\@tauri-apps+api@2.5.0\\node_modules\\@tauri-apps\\api\\core.js`,
    `${WIN}\\node_modules\\.pnpm\\@tauri-apps+api@2.5.0\\core.js`,
    'C:/repo/src/lib/tauri.ts',
    `${WIN}\\src\\lib\\tauri.ts`,
  ]
  for (const id of ids) {
    const { violations, found } = checkControllerBundle(leakBundle(id, 'c:\\repo'))
    assert.equal(found, true, id)
    assert.equal(violations.length, 1, id)
  }
})

test('a virtual module id (\\0 prefix) is normalised before matching', () => {
  assert.equal(normalizeModuleId('\0C:\\repo\\src\\lib\\tauri.ts?commonjs-proxy'), 'c:/repo/src/lib/tauri.ts?commonjs-proxy')
  assert.equal(checkControllerBundle(leakBundle('\0/repo/src/lib/tauri.ts?x')).violations.length, 1)
})

test('a missing controller entry is reported', () => {
  const b = bundle(chunk('main.js', [`${POSIX}/src/main.ts`], { entry: `${POSIX}/index.html` }))
  const result = checkControllerBundle(b)
  assert.equal(result.found, false)
  assert.equal(result.initialBytes, 0)

  const warnCtx = fakeContext()
  controllerBundleGuard().generateBundle.call(warnCtx, {}, b)
  assert.equal(warnCtx.calls.warn.length, 1)
  assert.match(warnCtx.calls.warn[0], /controller\.html entry chunk not found/)

  const errorCtx = fakeContext()
  assert.throws(() => controllerBundleGuard({ mode: 'error' }).generateBundle.call(errorCtx, {}, b))
  assert.equal(errorCtx.calls.error.length, 1)
})

test('warn mode reports violations through warn, never error, and still prints the size', () => {
  const ctx = fakeContext()
  const plugin = controllerBundleGuard()
  assert.equal(plugin.apply, 'build')
  plugin.configResolved({ root: POSIX })
  plugin.generateBundle.call(ctx, {}, leakBundle(`${POSIX}/src/lib/tauri.ts`))
  assert.equal(ctx.calls.error.length, 0)
  assert.equal(ctx.calls.warn.length, 1)
  assert.match(ctx.calls.warn[0], /lazy\.js: src\/lib\/tauri\.ts/)
  assert.equal(ctx.calls.info.length, 1)
  assert.match(ctx.calls.info[0], /phone initial JS 0\.1 KiB \(gzip /)
})

test('error mode fails the build on a violation', () => {
  const ctx = fakeContext()
  assert.throws(() => controllerBundleGuard({ mode: 'error' }).generateBundle.call(ctx, {}, leakBundle(`${POSIX}/node_modules/@tauri-apps/api/core.js`)))
  assert.equal(ctx.calls.error.length, 1)
  assert.equal(ctx.calls.warn.length, 0)
  assert.match(ctx.calls.error[0], /@tauri-apps\/api\/core\.js/)
})

test('the size line adds the CSS the initial chunks link, not lazy or desktop CSS', () => {
  const b = bundle(
    chunk('controller.js', [`${POSIX}/src/controller/main.ts`], {
      entry: `${POSIX}/controller.html`, imports: ['vue.js'], dynamicImports: ['lazy.js'], css: ['controller.css'],
    }),
    chunk('vue.js', [`${POSIX}/node_modules/vue/index.js`], { css: ['shared.css'] }),
    chunk('lazy.js', [`${POSIX}/src/controller/Lazy.vue`], { css: ['lazy.css'] }),
    chunk('main.js', [`${POSIX}/src/main.ts`], { entry: `${POSIX}/index.html`, css: ['app.css'] }),
    cssAsset('controller.css', 1024),
    cssAsset('shared.css', 1024),
    cssAsset('lazy.css', 4096),
    cssAsset('app.css', 8192),
  )
  assert.deepEqual(checkControllerBundle(b).initialCss.map((a) => a.fileName).sort(), ['controller.css', 'shared.css'])
  const ctx = fakeContext()
  controllerBundleGuard({ mode: 'error' }).generateBundle.call(ctx, {}, b)
  assert.deepEqual(ctx.calls.error, [])
  assert.match(ctx.calls.info[0], /in 2 chunk\(s\), CSS 2\.0 KiB \(gzip [\d.]+ KiB\) in 2 file\(s\)$/)
})

test('vite.config wires the guard in error mode', () => {
  const config = readFileSync(fileURLToPath(new URL('../../../vite.config.ts', import.meta.url)), 'utf8')
  assert.match(config, /controllerBundleGuard\(\{ mode: 'error' \}\)/)
})

test('a clean bundle prints only the size line', () => {
  const ctx = fakeContext()
  controllerBundleGuard({ mode: 'error' }).generateBundle.call(ctx, {}, leakBundle(`${POSIX}/src/controller/App.vue`))
  assert.deepEqual(ctx.calls.warn, [])
  assert.deepEqual(ctx.calls.error, [])
  assert.equal(ctx.calls.info.length, 1)
})

test('warning lines strip the project root even when it contains a src folder', () => {
  const cases = [
    { root: '/home/me/src/puppeteer', id: '/home/me/src/puppeteer/src/lib/tauri.ts' },
    { root: 'C:\\Users\\me\\src\\puppeteer', id: 'C:\\Users\\me\\src\\puppeteer\\src\\lib\\tauri.ts' },
    { root: 'C:/Users/me/src/puppeteer/', id: 'c:\\Users\\me\\src\\puppeteer\\src\\lib\\tauri.ts' },
  ]
  for (const { root, id } of cases) {
    const ctx = fakeContext()
    const plugin = controllerBundleGuard()
    plugin.configResolved({ root })
    plugin.generateBundle.call(ctx, {}, leakBundle(id, root))
    assert.match(ctx.calls.warn[0], /\n {2}lazy\.js: src\/lib\/tauri\.ts \(/, root)
  }
})

test('a module outside the root keeps its full id; node_modules ids stay short', () => {
  const ctx = fakeContext()
  const plugin = controllerBundleGuard()
  plugin.configResolved({ root: '/home/me/src/puppeteer' })
  plugin.generateBundle.call(ctx, {}, bundle(
    chunk('controller.js', ['/home/me/src/puppeteer/src/controller/main.ts'], { entry: '/home/me/src/puppeteer/controller.html', imports: ['a.js'] }),
    chunk('a.js', ['/elsewhere/src/lib/tauri.ts', '/home/me/src/puppeteer/node_modules/.pnpm/@tauri-apps+api@2.5.0/node_modules/@tauri-apps/api/core.js']),
  ))
  assert.match(ctx.calls.warn[0], /a\.js: \/elsewhere\/src\/lib\/tauri\.ts \(/)
  assert.match(ctx.calls.warn[0], /a\.js: @tauri-apps\/api\/core\.js \(/)
})
