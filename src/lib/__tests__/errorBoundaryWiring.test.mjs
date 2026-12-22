// Pins where the error boundaries and the global error logging are wired
// (source text). The runtime tests (errorBoundary*Runtime.test.mjs) prove the
// behaviour; this keeps each pane wrapped, KeepAlive's contract unchanged, and
// the phone controller out of it.
// Run: node --test src/lib/__tests__/errorBoundaryWiring.test.mjs
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync, statSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = fileURLToPath(new URL('../../../', import.meta.url))
const read = (path) => readFileSync(join(ROOT, path), 'utf8')
const squash = (s) => s.replace(/\s+/g, ' ')

test('main.ts installs the global error logging before mounting', () => {
  const src = read('src/main.ts')
  const install = src.indexOf('installGlobalErrorLogging(app, router, currentWindowLabel())')
  assert.ok(install > 0)
  assert.ok(install < src.indexOf("app.mount('#app')"))
})

test('App.vue: RouterView slot > ErrorBoundary > KeepAlive > keyed component; cache contract unchanged', () => {
  const src = squash(read('src/App.vue'))
  assert.match(src, /<RouterView v-slot="\{ Component \}"> <ErrorBoundary name="main" :reset-key="route\.fullPath"> <KeepAlive :include="CACHED_VIEWS" :max="8"> <component :is="Component" :key="routeKey" \/> <\/KeepAlive> <\/ErrorBoundary> <\/RouterView>/)
  assert.match(src, /const CACHED_VIEWS = \[ 'ServersView', 'SessionSearchView', \]/)
  assert.match(src, /const routeKey = computed\(\(\) => isRunRoute\.value \? `run-\$\{route\.params\.projectId\}` : String\(route\.name \?\? route\.path\), \)/)
})

test('AppPopoutHost: every pop-out view and the session RouterView are wrapped', () => {
  const src = squash(read('src/components/app/AppPopoutHost.vue'))
  const views = {
    FileViewerWindow: 'isFileWindow', PermissionWindow: 'isPermissionWindow', ItemWindow: 'isItemWindow',
    SecretNotesWindow: 'isSecretNotesWindow', SlackThreadsWindow: 'isSlackWindow', PrInboxWindow: 'isPrInboxWindow',
    CalendarWindow: 'isCalendarWindow', SettingsWindow: 'isSettingsWindow', StatsWindow: 'isStatsWindow',
  }
  for (const [view, flag] of Object.entries(views)) {
    assert.ok(src.includes(`<ErrorBoundary v-else-if="${flag}" name="popout"><${view} /></ErrorBoundary>`), view)
  }
  assert.ok(src.includes('<ErrorBoundary name="popout" :reset-key="route.fullPath"> <RouterView /> </ErrorBoundary>'))
})

test('RunView: the log pane and the Changed files tab each sit in a boundary; tab bars stay outside', () => {
  const src = squash(read('src/views/RunView.vue'))
  assert.ok(src.includes(`<template #log> <ErrorBoundary name="log" :reset-key="currentRunId ?? ''"><RunLogPane /></ErrorBoundary> </template>`))
  assert.ok(src.includes(`<div v-if="hasChangedTab" v-show="showingChanged" class="flex min-h-0 flex-1 flex-col"> <ErrorBoundary name="changed" :reset-key="currentRunId ?? ''"><ChangedFilesTab /></ErrorBoundary> </div>`))
  assert.ok(src.includes('<template #tabbar><SessionTabBar'))
})

test('FileTabView: one boundary per tab, inside the v-show wrapper', () => {
  const src = squash(read('src/components/sessions/FileTabView.vue'))
  assert.match(src, /<div v-for="tab in mounted" v-show="activeId === tab\.id" :key="`\$\{runId\}\|\$\{tab\.id\}`" class="flex min-h-0 flex-1 flex-col" > <ErrorBoundary name="file" :reset-key="tab\.path"> <FileViewer class="flex-1"/)
})

test('globalErrors.ts imports nothing that can reach the network', () => {
  const imports = [...read('src/lib/globalErrors.ts').matchAll(/from '([^']+)'/g)].map((m) => m[1]).sort()
  assert.deepEqual(imports, ['./uiErrorLog', '@tauri-apps/api/core', 'vue', 'vue-router'])
})

test('the phone controller is untouched: no import of the boundary or the logging', () => {
  const walk = (dir) => readdirSync(dir).flatMap((name) => {
    const path = join(dir, name)
    return statSync(path).isDirectory() ? walk(path) : [path]
  })
  for (const file of walk(join(ROOT, 'src/controller'))) {
    const src = readFileSync(file, 'utf8')
    assert.doesNotMatch(src, /globalErrors|ErrorBoundary|log_ui_error/, file)
  }
})

test('the error card is built from EmptyState (DESIGN_SYSTEM §4), announced as an alert', () => {
  const src = squash(read('src/components/ErrorBoundary.vue'))
  assert.match(src, /import \{ Button, EmptyState \} from '@\/components\/ui'/)
  assert.match(src, /<div v-if="error" role="alert"[^>]*> <EmptyState :icon="AlertTriangle" :title="t\('common\.errorBoundary\.title'\)" :hint="t\('common\.errorBoundary\.body'\)"/)
})
