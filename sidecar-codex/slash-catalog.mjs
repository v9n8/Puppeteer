// The `/` list of a Codex run: the built-ins of slash.mjs, the skills of
// skills/list, the plugins of plugin/list and the custom prompts
// (codex-prompts.mjs), each with its source for the palette's marks.
// main.mjs puts it on system.init; a list not ready by then, and every
// refresh the palette asks for (stdin {type:"slash_refresh"}), follows as
// {type:"system",subtype:"slash_commands",slash_commands,slash_command_meta}.
//
// Codex 0.177.1 reports skill paths, enabled flags and scopes. Older replies
// can lack some metadata; a list of the wrong type still fails its group.
import { join } from 'node:path'
import { homedir } from 'node:os'
import { codexCaps, unknownMethod } from './codex-caps.mjs'
import { expandPrompt, matchPromptCall, readPromptDirs } from './codex-prompts.mjs'

// slash.mjs runs these; a prompt of the same name is not listed or expanded.
const BUILTINS = ['compact', 'review']
// Kept in step with draftCodexSlashMeta in src/lib/codexSlash.ts (`btw`: Puppeteer's side chat).
const RESERVED = new Set([...BUILTINS, 'clear', 'init', 'model', 'effort', 'usage', 'status', 'diff', 'mcp', 'help', 'new', 'btw'])
const SKILL_PREFIX = 'skill:'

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
    .map((s) => ({
      name: s.name, path: str(s.path),
      source: s.scope === 'repo' ? 'project' : s.pluginId ? 'plugin' : s.scope === 'user' ? 'global' : 'builtin',
      description: str(s.description) ?? str(s.shortDescription),
    }))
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
 * `request(method, params)` resolves to the app-server's reply (as main.mjs's).
 * `pluginsOff`: the run turns plugins off, so none is listed (it could not run).
 * `timeoutMs` bounds each list call; `initWaitMs` how long start() holds init.
 */
export function createSlashCatalog({ request, caps, cwd, codexHome, globalCodexHome, warn, emit, pluginsOff = false, timeoutMs = 10_000, initWaitMs = 2_000 }) {
  const cache = { skills: [], plugins: [], prompts: [] }
  // Methods this run does not call: off in caps, or refused as unknown once.
  const skipped = new Set()
  if (caps['skills/list'] === false) skipped.add('skills/list')
  if (caps['plugin/list'] === false || pluginsOff) skipped.add('plugin/list')
  let loading = null
  let skillsLoading = null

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

  const readPrompts = () => readPromptDirs([
    ...(globalCodexHome ? [{ dir: join(globalCodexHome, 'prompts'), root: globalCodexHome, source: 'prompt' }] : []),
    { dir: join(codexHome, 'prompts'), source: 'prompt', masksEarlier: !!globalCodexHome },
    { dir: join(cwd, '.codex', 'prompts'), root: cwd, source: 'prompt' },
  ], warn)

  /** Fetches every group (one load at a time); never rejects. */
  function load() {
    loading ??= Promise.all([
      skillsLoading = settle('skills', 'skills/list', () => list('skills/list', { cwds: [cwd] }, parseSkills))
        .finally(() => { skillsLoading = null }),
      settle('plugins', 'plugin/list', () => list('plugin/list', {}, parsePlugins)),
      settle('prompts', 'prompts', readPrompts),
    ]).finally(() => { loading = null })
    return loading
  }

  /** `{ slash_commands, slash_command_meta }`, index-aligned. */
  function commands() {
    const promptNames = new Set(cache.prompts.map((prompt) => prompt.name))
    const names = new Set()
    const skills = cache.skills.flatMap(({ name, path, source, description }) => {
      const display = path && (promptNames.has(name) || RESERVED.has(name)) ? SKILL_PREFIX + name : name
      if (RESERVED.has(display) || names.has(display)) return []
      names.add(display)
      return [{ name: display, source, description }]
    })
    const meta = [
      ...BUILTINS.map((name) => ({ name, source: 'builtin' })),
      ...skills,
      ...cache.plugins,
      ...cache.prompts.filter((p) => !RESERVED.has(p.name) && !p.name.startsWith(SKILL_PREFIX))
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

  /** Read a called prompt even when the first catalog refresh is still in flight. */
  async function resolve(text) {
    const call = matchPromptCall(text)
    if (!call || RESERVED.has(call.name)) return { text }
    const explicitSkill = call.name.startsWith(SKILL_PREFIX)
    if (!explicitSkill) {
      const prompt = (await readPrompts()).find((p) => p.name === call.name)
      if (prompt) return { text: expandPrompt(prompt.body, call.rest, prompt.argumentStyle) }
    }
    await skillsLoading
    const name = explicitSkill ? call.name.slice(SKILL_PREFIX.length) : call.name
    const skill = cache.skills.find((s) => s.name === name && s.path)
    return skill ? { text: `$${skill.name}${call.rest ? ` ${call.rest}` : ''}`, skill: { type: 'skill', name: skill.name, path: skill.path } } : { text }
  }

  /** A stdin command main.mjs does not handle itself. */
  function handle(cmd) {
    if (cmd?.type === 'slash_refresh') refresh()
  }

  return { load, start, refresh, commands, resolve, handle }
}

// A tool-less session (a side task) lists nothing and expands nothing.
const NO_SLASH = { start: async () => {}, commands: () => ({}), resolve: async (text) => ({ text }), handle: () => {} }

/**
 * The catalog of main.mjs's session: `args` are the codex args (plugins off?),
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
    globalCodexHome: env.PUPPETEER_CODEX_GLOBAL_HOME,
    pluginsOff: pluginsTurnedOff(args),
    timeoutMs: 10_000 * scale,
    initWaitMs: 2_000 * scale,
    warn: (t) => note(`⚠ ${t}`, 'warn'),
    emit: (c) => out({ type: 'system', subtype: 'slash_commands', ...c }),
  })
}
