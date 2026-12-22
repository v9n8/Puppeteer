import { defineConfig } from 'vite'
import vue from '@vitejs/plugin-vue'
import tailwindcss from '@tailwindcss/vite'
import VueInspector from 'vite-plugin-vue-inspector'
import { fileURLToPath, URL } from 'node:url'
import { readFileSync } from 'node:fs'
import { controllerBundleGuard } from './scripts/controller-bundle-guard.mjs'

const host = process.env.TAURI_DEV_HOST

// Tauri adds its CSP (tauri.conf.json `app.security.csp`) only to pages it
// serves itself; in `pnpm dev` the webview loads this server directly, so the
// policy would never run before a release. Sent here as Report-Only: nothing is
// blocked, every violation shows in the Web Inspector console. The HMR
// WebSocket is dev-only, so only this copy allows it.
function devCspReportOnly(): string {
  const conf = JSON.parse(readFileSync(new URL('./src-tauri/tauri.conf.json', import.meta.url), 'utf8'))
  const csp: Record<string, string[]> = { ...conf.app.security.csp }
  csp['connect-src'] = [...csp['connect-src'], 'ws://localhost:*', ...(host ? [`ws://${host}:*`] : [])]
  return Object.entries(csp).map(([name, sources]) => `${name} ${sources.join(' ')}`).join('; ')
}

export default defineConfig(async () => ({
  plugins: [
    vue(),
    tailwindcss(),
    VueInspector({ toggleComboKey: false }),
    // The two pages share one Rollup graph: fail the build when Tauri code or
    // the desktop's strings reach the phone's controller.html bundle, and log
    // its initial JS + CSS size.
    controllerBundleGuard({ mode: 'error' }),
  ],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
    },
  },
  build: {
    // Multi-page: the Tauri app (index.html) and the standalone Controller web
    // client (controller.html, U4) build into the same dist so the Controller
    // bundle can be deployed statically on the VPS next to the relay.
    rollupOptions: {
      input: {
        main: fileURLToPath(new URL('./index.html', import.meta.url)),
        controller: fileURLToPath(new URL('./controller.html', import.meta.url)),
      },
    },
  },
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    headers: { 'Content-Security-Policy-Report-Only': devCspReportOnly() },
    host: host || false,
    hmr: host
      ? {
          protocol: 'ws',
          host,
          port: 1421,
        }
      : undefined,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
}))
