// Bundle guard for the standalone Controller web client (controller.html).
//
// index.html (the Tauri app), controller.html and bridge.html build in one
// Rollup graph, so a shared chunk can pull Tauri code into the page the phone
// loads without any direct import; ESLint cannot see that. This walks every
// chunk reachable from the controller entry (static and dynamic imports),
// reports each forbidden module, and prints the phone's initial JS size.
//
// Wired as a Vite plugin in vite.config.ts, so it runs on every `vite build`
// (`pnpm build:vite`, CI, `tauri build`). Default mode is 'warn': the known
// leaks are reported without failing the build until they are fixed.
// Tests: src/lib/__tests__/controllerBundleGuard.test.mjs.
import { gzipSync } from 'node:zlib'

/** Modules the Controller bundle must not contain, matched on normalised ids. */
export const FORBIDDEN = [
  { pattern: /\/node_modules\/(?:@tauri-apps\/|\.pnpm\/@tauri-apps\+)/, why: 'Tauri API' },
  { pattern: /\/src\/lib\/tauri\.ts(?:$|\?)/, why: 'Tauri invoke' },
  { pattern: /\/src\/lib\/ipc\//, why: 'Tauri IPC shim' },
]

/**
 * Rollup module id → comparable form: no virtual-module `\0` prefix, `/` only,
 * lower-case drive letter. Windows ids may come as `C:\…` or `C:/…`.
 */
export function normalizeModuleId(id) {
  return id
    .replace(/^\0/, '')
    .replace(/\\/g, '/')
    .replace(/^([A-Za-z]):/, (_m, drive) => `${drive.toLowerCase()}:`)
}

/** The entry chunk Rollup emitted for `controller.html`, or null. */
export function controllerEntry(bundle) {
  for (const out of Object.values(bundle)) {
    if (out.type !== 'chunk' || !out.isEntry || !out.facadeModuleId) continue
    if (normalizeModuleId(out.facadeModuleId).endsWith('/controller.html')) return out
  }
  return null
}

/** Every chunk reachable from `entry`; `dynamic` follows dynamic imports too. */
export function reachableChunks(bundle, entry, dynamic = true) {
  const seen = new Map()
  const stack = [entry]
  while (stack.length) {
    const chunk = stack.pop()
    if (seen.has(chunk.fileName)) continue
    seen.set(chunk.fileName, chunk)
    const next = dynamic ? [...chunk.imports, ...chunk.dynamicImports] : chunk.imports
    for (const file of next) {
      const out = bundle[file]
      if (out?.type === 'chunk') stack.push(out)
    }
  }
  return [...seen.values()]
}

/**
 * Check a Rollup output bundle. `violations` lists `{ chunk, module, why }`;
 * `initialChunks` / `initialBytes` are what the phone downloads before
 * anything lazy (entry + static imports); `found` is false without an entry.
 */
export function checkControllerBundle(bundle) {
  const entry = controllerEntry(bundle)
  if (!entry) return { found: false, violations: [], initialChunks: [], initialBytes: 0 }
  const violations = []
  for (const chunk of reachableChunks(bundle, entry)) {
    for (const rawId of Object.keys(chunk.modules ?? {})) {
      const id = normalizeModuleId(rawId)
      const hit = FORBIDDEN.find((rule) => rule.pattern.test(id))
      if (hit) violations.push({ chunk: chunk.fileName, module: id, why: hit.why })
    }
  }
  const initialChunks = reachableChunks(bundle, entry, false)
  const initialBytes = initialChunks.reduce((n, c) => n + Buffer.byteLength(c.code ?? ''), 0)
  return { found: true, violations, initialChunks, initialBytes }
}

/**
 * Normalised id → what a warning shows: the package path for node_modules
 * (`@tauri-apps/api/core.js`), else the path under `root` (normalised, no
 * trailing `/`), else the full id.
 */
function shortModuleId(id, root) {
  if (id.includes('/node_modules/')) return id.replace(/^.*\/node_modules\//, '')
  return root && id.startsWith(`${root}/`) ? id.slice(root.length + 1) : id
}

const kib = (bytes) => (bytes / 1024).toFixed(1)

/**
 * Vite plugin; `mode: 'error'` fails the build instead of warning. Rollup
 * prefixes every message with `[plugin puppeteer:controller-bundle-guard]`.
 */
export function controllerBundleGuard({ mode = 'warn' } = {}) {
  let root = ''
  return {
    name: 'puppeteer:controller-bundle-guard',
    apply: 'build',
    configResolved(config) {
      root = normalizeModuleId(config.root).replace(/\/+$/, '')
    },
    generateBundle(_options, bundle) {
      const report = (message) => (mode === 'error' ? this.error(message) : this.warn(message))
      const { found, violations, initialChunks, initialBytes } = checkControllerBundle(bundle)
      if (!found) {
        report('controller.html entry chunk not found')
        return
      }
      if (violations.length) {
        const lines = violations.map((v) => `  ${v.chunk}: ${shortModuleId(v.module, root)} (${v.why})`)
        report(`${violations.length} forbidden module(s) reachable from controller.html\n${lines.join('\n')}`)
      }
      const gzipBytes = initialChunks.reduce((n, c) => n + gzipSync(c.code ?? '').length, 0)
      this.info(`phone initial JS ${kib(initialBytes)} KiB (gzip ${kib(gzipBytes)} KiB) in ${initialChunks.length} chunk(s)`)
    },
  }
}
