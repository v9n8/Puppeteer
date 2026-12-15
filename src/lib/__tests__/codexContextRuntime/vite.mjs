// Loads the app's real modules and SFCs in Node through Vite (`ssrLoadModule`)
// with the app's aliases. `@vitejs/plugin-vue` is asked for CLIENT output (render
// functions, not SSR string renderers) so Vue's custom renderer can mount the
// components and their event listeners. No port, no HMR, no watcher; each run
// gets its own cache dir under the OS temp dir, removed on close, so the shared
// node_modules/.vite is untouched and nothing is left behind.
import { mkdtemp, rm } from 'node:fs/promises'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'
import { createServer } from 'vite'
import vue from '@vitejs/plugin-vue'

const ROOT = fileURLToPath(new URL('../../../../', import.meta.url))

function clientVue() {
  const plugin = vue()
  const asClient = (opt) => ({ ...opt, ssr: false })
  return {
    ...plugin,
    load(id, opt) {
      // Styles carry no behaviour; skip PostCSS/Tailwind entirely.
      if (/[?&]vue&type=style/.test(id)) return ''
      return plugin.load.call(this, id, asClient(opt))
    },
    transform(code, id, opt) {
      if (/[?&]vue&type=style/.test(id)) return { code: '' }
      return plugin.transform.call(this, code, id, asClient(opt))
    },
  }
}

/**
 * @param {Record<string, string>} [replace] absolute module path → fixture module
 * path (only boundary modules: transport, never a product decision).
 */
export async function startVite(replace = {}) {
  const cacheDir = await mkdtemp(join(tmpdir(), 'puppeteer-vite-runtime-'))
  const removeCache = () => rm(cacheDir, { recursive: true, force: true })
  const server = await createServer({
    configFile: false,
    root: ROOT,
    cacheDir,
    logLevel: 'error',
    appType: 'custom',
    clearScreen: false,
    plugins: [
      {
        name: 'codex-runtime-fixture-boundaries',
        enforce: 'pre',
        async resolveId(source, importer, options) {
          const resolved = await this.resolve(source, importer, { ...options, skipSelf: true })
          const target = resolved && replace[resolved.id]
          return target ? { id: target } : null
        },
      },
      clientVue(),
    ],
    // Same aliases as vite.config.ts (the dev/build config also loads Tailwind and
    // the inspector, which a Node fixture does not need).
    resolve: {
      alias: [
        { find: /^@tauri-apps\/api\/core$/, replacement: `${ROOT}src/lib/ipc/core.ts` },
        { find: /^@tauri-apps\/api\/event$/, replacement: `${ROOT}src/lib/ipc/event.ts` },
        { find: /^@tauri-real\/core$/, replacement: `${ROOT}node_modules/@tauri-apps/api/core.js` },
        { find: /^@tauri-real\/event$/, replacement: `${ROOT}node_modules/@tauri-apps/api/event.js` },
        { find: '@', replacement: `${ROOT}src` },
      ],
    },
    optimizeDeps: { noDiscovery: true, include: [] },
    server: { middlewareMode: true, hmr: false, ws: false, watch: null, preTransformRequests: false },
    ssr: { noExternal: ['@tauri-apps/api'] },
  }).catch(async (err) => {
    await removeCache()
    throw err
  })
  return {
    root: ROOT,
    load: (path) => server.ssrLoadModule(path.startsWith('/') ? path : `/${path}`),
    close: async () => {
      try {
        await server.close()
      } finally {
        await removeCache()
      }
    },
  }
}
