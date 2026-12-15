// Mounts the real phone Controller root (`src/controller/App.vue`) with its real
// run store, selection computeds, `SessionView.vue` and `SessionUsageBar.vue`.
// The relay connection is the fixture in ./connection.mjs (a stored session
// token makes App reconnect on mount, as on a real reopen); frames go through
// the real `parseStreamPayload` into `createRunStore().apply`.
import { createRenderer, nextTick } from 'vue'
import { findAll, nodeOps, textOf } from './dom.mjs'
import { settle } from './desktop.mjs'
import { ACCT_A, ACCT_B, CATALOG, PROJECT, SOL, toNdjson } from './events.mjs'

const { createApp } = createRenderer(nodeOps)

/** What the Host's `remote::model_options` sends: verified rows per account, with `context_window`. */
export function modelOptionsFrame() {
  const rows = (key) => CATALOG[key].map(({ value, label, context_window }) =>
    ({ value, label, ...(context_window ? { context_window } : {}) }))
  return {
    kind: 'engine_model_options',
    engines: [{ id: 'codex', label: 'Codex', models: [] }],
    claude_models: [], codex_models: rows(ACCT_A),
    claude_accounts: [],
    codex_accounts: [{ id: ACCT_A, label: 'Account A', is_default: true }, { id: ACCT_B, label: 'Account B', is_default: false }],
    model_sources: [
      { engine: 'codex', account_id: ACCT_A, models: rows(ACCT_A), default_model: SOL, reported_default: null },
      { engine: 'codex', account_id: ACCT_B, models: rows(ACCT_B), default_model: SOL, reported_default: null },
    ],
    project_defaults: {}, default_engine: 'codex',
  }
}

export const runInfo = (id, status = 'done', engine = 'codex') => ({
  id, project_id: PROJECT, project_name: 'Fixture project', title: `Fixture ${id}`, type: 'session', status,
  engine, created_at: '2026-12-15T00:00:00Z',
})
export const runMeta = (id, model, account, engine = 'codex') => ({
  kind: 'run_meta', run_id: id, engine, model, permission_mode: '', claude_account_id: null,
  codex_account_id: account,
})
/** A run's log replayed as history, split in two batches like a long log. */
export function historyFrames(id, events) {
  const lines = toNdjson(events)
  const cut = Math.ceil(lines.length / 2)
  return [
    { kind: 'history', run_id: id, lines: lines.slice(0, cut), done: false },
    { kind: 'history', run_id: id, lines: lines.slice(cut), done: true },
  ]
}

export async function loadController(vite, fixtureConnectionPath) {
  const [app, { i18n, setLocale }, fixture] = await Promise.all([
    vite.load('src/controller/App.vue'),
    vite.load('src/i18n/index.ts'),
    vite.load(fixtureConnectionPath),
  ])
  return { App: app.default, i18n, setLocale, fixture }
}

/**
 * @param {{ onConnect(conn): void, onCommand?(conn, cmd): void }} host the fixture Host's answers
 */
export async function mountController(mods, { runId, host, locale = 'en' }) {
  mods.setLocale(locale)
  mods.fixture.host.current = host
  const link = {
    relay_url: 'wss://relay.fixture.invalid', host_fingerprint: 'f0'.repeat(32), rendezvous_code: 'rv-fx',
    run_id: runId, link_secret: '0a'.repeat(32),
  }
  // A stored token (reopen without OTP) plus the run's link in the URL hash: App
  // reattaches and lands on that run, as when a phone opens a run's link again.
  localStorage.setItem('puppeteer.controller.session.v1', JSON.stringify({ ...link, token: 'token-fx', last_used_at: Date.now() }))
  location.hash = `#${JSON.stringify(link)}`
  const errors = []
  const app = createApp(mods.App)
  app.config.errorHandler = (err, _vm, info) => errors.push({ err, info })
  app.config.warnHandler = () => {}
  app.use(mods.i18n)
  const root = nodeOps.createElement('div')
  app.mount(root)
  await settle(12)
  const conn = () => mods.fixture.connections.at(-1)
  // The usage bar's Codex meter: the element labelled with its full reading.
  const meter = () => findAll(root, (n) => typeof n.attrs?.['aria-label'] === 'string' && n.attrs.title === n.attrs['aria-label']
    && /^Context /.test(n.attrs.title))[0] ?? null
  return {
    root, errors, conn,
    meter,
    meterText: () => (meter() ? textOf(meter()) : null),
    meterTitle: () => meter()?.attrs.title ?? null,
    meterFill: () => (meter() ? findAll(meter(), (n) => !!n.style?.width)[0] ?? null : null),
    async deliver(...frames) {
      for (const frame of frames) conn().deliver(frame)
      await nextTick()
      await settle(3)
    },
    async unmount() {
      app.unmount()
      mods.fixture.host.current = null
      localStorage.clear()
      location.hash = ''
      await settle(2)
    },
  }
}
