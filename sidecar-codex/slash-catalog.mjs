// The `/` list of a Codex run: the built-ins of slash.mjs, the skills of
// skills/list, the plugins of plugin/list and the custom prompts
// (codex-prompts.mjs), each with its source for the palette's marks.
// index.mjs puts it on system.init; a list not ready by then, and every
// refresh the palette asks for (stdin {type:"slash_refresh"}), follows as
// {type:"system",subtype:"slash_commands",slash_commands,slash_command_meta}.
//
// UNVERIFIED: the repo's fixtures hold method names only, so the params and
// reply shapes of skills/list and plugin/list are read tolerantly: a missing
// list is no entries, a list of the wrong type is a failed group.
import { join } from 'node:path'
import { homedir } from 'node:os'
import { codexCaps, unknownMethod } from './codex-caps.mjs'
import { expandPrompt, matchPromptCall, readPromptDirs } from './codex-prompts.mjs'

// slash.mjs runs these; a prompt of the same name is not listed or expanded.
const BUILTINS = ['compact', 'review']

const str = (v) => (typeof v === 'string' && v ? v : undefined)

/** Whether codex `args` leave plugins off (`-c features.plugins=false`, the last one wins). */
export function pluginsTurnedOff(args) {
  const last = args.filter((a) => /^features\.plugins=/.test(String(a))).at(-1)
  return last === 'features.plugins=false'
}

// Skill scope `repo` is the project's own; user / system / admin reach every project.
function parseSkills(result) {
  const lists = Array.isArray(result?.data) ? result.data.map((d) => d?.skills) : [result?.skills]
  if (lists.some((l) => l !== undefined && !Array.isArray(l))) return null
  return lists.flatMap((l) => l ?? [])
    .filter((s) => str(s?.name) && s.enabled !== false)
    .map((s) => ({ name: s.name, source: s.scope === 'repo' ? 'project' : 'global', description: str(s.description) ?? str(s.shortDescription) }))
}

function parsePlugins(result) {
  const lists = Array.isArray(result?.marketplaces)
    ? result.marketplaces.map((m) => m?.plugins)
    : [result?.plugins ?? result?.data]
  if (lists.some((l) => l !== undefined && !Array.isArray(l))) return null
  return lists.flatMap((l) => l ?? [])
    .filter((p) => str(p?.name ?? p?.id) && p.installed !== false && p.enabled !== false)
    .map((p) => ({ name: p.name ?? p.id, source: 'plugin', description: str(p.description) }))
}

/**
 * `request(method, params)` resolves to the app-server's reply (as index.mjs's).
 * `pluginsOff`: the run turns plugins off, so none is listed (it could not run).
 * `timeoutMs` bounds each list call; `initWaitMs` how long start() holds init.
 */
export function createSlashCatalog({ request, caps, cwd, codexHome, warn, emit, pluginsOff = false, timeoutMs = 10_000, initWaitMs = 2_000 }) {
  const cache = { skills: [], plugins: [], prompts: [] }
  // Methods this run does not call: off in caps, or refused as unknown once.
  const skipped = new Set()
  if (caps['skills/list'] === false) skipped.add('skills/list')
  if (caps['plugin/list'] === false || pluginsOff) skipped.add('plugin/list')
  let loading = null

  async function list(method, params, parse) {
    if (skipped.has(method)) return []
    let timer
    const timeout = new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`timed out after ${timeoutMs / 1000}s`)), timeoutMs) })
    const res = await Promise.race([request(method, params), timeout]).finally(() => clearTimeout(timer))
    if (unknownMethod(res, method)) { skipped.add(method); return [] }
    if (res?.error) throw new Error(res.error.message || JSON.stringify(res.error))
    const entries = parse(res?.result)
    if (!entries) throw new Error('unexpected reply shape')
    return entries
  }

  // A failed group keeps what it last listed (nothing on the first load).
  async function settle(group, label, fetch) {
    try {
      cache[group] = await fetch()
    } catch (e) {
      warn(`${label} failed, the / list keeps its last entries for it: ${e?.message || e}`)
    }
  }

  /** Fetches every group (one load at a time); never rejects. */
  function load() {
    loading ??= Promise.all([
      settle('skills', 'skills/list', () => list('skills/list', { cwds: [cwd] }, parseSkills)),
      settle('plugins', 'plugin/list', () => list('plugin/list', {}, parsePlugins)),
      settle('prompts', 'prompts', () => readPromptDirs([
        { dir: join(codexHome, 'prompts'), source: 'prompt' },
        { dir: join(cwd, '.codex', 'prompts'), root: cwd, source: 'prompt' },
      ], warn)),
    ]).finally(() => { loading = null })
    return loading
  }

  /** `{ slash_commands, slash_command_meta }`, index-aligned. */
  function commands() {
    const meta = [
      ...BUILTINS.map((name) => ({ name, source: 'builtin' })),
      ...cache.skills,
      ...cache.plugins,
      ...cache.prompts.filter((p) => !BUILTINS.includes(p.name))
        .map(({ name, source, description, argumentHint }) => ({ name, source, description, argumentHint })),
    ]
    return { slash_commands: meta.map((m) => m.name), slash_command_meta: meta }
  }

  /** Loads for system.init, holding it `initWaitMs` at most; a later finish is emitted. */
  async function start() {
    let late = false
    let timer
    const loaded = load().then(() => { if (late) emit(commands()) })
    await Promise.race([loaded, new Promise((resolve) => { timer = setTimeout(resolve, initWaitMs) })])
    clearTimeout(timer)
    late = true
  }

  /** Re-reads every group, then emits the list (the cached part of a failed group included). */
  function refresh() {
    return load().then(() => emit(commands()))
  }

  /** The text sent for a prompt: `/prompt args` expanded, anything else as is. */
  function expand(text) {
    const call = matchPromptCall(text)
    if (!call || BUILTINS.includes(call.name)) return text
    const prompt = cache.prompts.find((p) => p.name === call.name)
    return prompt ? expandPrompt(prompt.body, call.rest) : text
  }

  /** A stdin command index.mjs does not handle itself. */
  function handle(cmd) {
    if (cmd?.type === 'slash_refresh') refresh()
  }

  return { load, start, refresh, commands, expand, handle }
}

// A tool-less session (a side task) lists nothing and expands nothing.
const NO_SLASH = { start: async () => {}, commands: () => ({}), expand: (text) => text, handle: () => {} }

/**
 * The catalog of index.mjs's session: `args` are the codex args (plugins off?),
 * `note` / `out` its log and stdout. Bounds scale with the RPC timeouts (tests).
 */
export function slashCatalogFor({ noTools, cwd, args, request, note, out, env = process.env }) {
  if (noTools) return NO_SLASH
  const scale = Number(env.PUPPETEER_CODEX_RPC_TIMEOUT_SCALE) > 0 ? Number(env.PUPPETEER_CODEX_RPC_TIMEOUT_SCALE) : 1
  return createSlashCatalog({
    request,
    caps: codexCaps(env.PUPPETEER_CODEX_VERSION),
    cwd,
    codexHome: env.CODEX_HOME || join(homedir(), '.codex'),
    pluginsOff: pluginsTurnedOff(args),
    timeoutMs: 10_000 * scale,
    initWaitMs: 2_000 * scale,
    warn: (t) => note(`⚠ ${t}`, 'warn'),
    emit: (c) => out({ type: 'system', subtype: 'slash_commands', ...c }),
  })
}
