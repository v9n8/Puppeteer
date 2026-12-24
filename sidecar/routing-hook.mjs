// Sub-agent ceiling (QO-06): a sub-agent never runs on a stronger model family
// than its session. The user picked the session's model to save quota; an
// `Agent` call that asks for more is lowered to the session's family before the
// CLI runs it. Only the ceiling: a floor would hang on the `[kind]` the agent
// writes itself, which is easy to get wrong.
//
// The broker turns this on with PUPPETEER_ROUTING_CEILING=1 (main.mjs), never
// for a side task (noTools). Each lowered call is reported as
//   { "type": "_puppeteer_routing_clamp", tool_use_id, from, to }
// for the app's routing record: the stream's `tool_use` still shows the input
// the agent asked for, not the one the hook put in its place.
//
// The hook only rewrites the input; it decides no permission, so a session that
// asks before a tool runs still asks.
//
// When some model is turned off, the broker also sets PUPPETEER_ROUTING_ACTIVE:
// the aliases a sub-agent may still run (src-tauri/src/runs/routing/runtime_guard.rs).
// A call whose alias is not in it keeps its family when the session runs an id
// of that family: `model` is removed, so the sub-agent runs on the session's
// model, reported with `to: "inherit"`. Else it moves to the nearest alias that
// is in it, never above the ceiling; with none left `model` is removed too. The
// tool takes only the aliases, never an id, so an id is never written. Unset:
// the ceiling alone.

const RANK = { haiku: 1, sonnet: 2, opus: 3 }

// The family of an alias or a Claude id, as the app reads it
// (`routing::tier::Model::family`): Fable counts as Opus. Unknown → undefined.
export function modelFamily(model) {
  const m = String(model ?? '').trim().toLowerCase()
  if (m.includes('fable') || m.includes('opus')) return 'opus'
  if (m.includes('sonnet')) return 'sonnet'
  if (m.includes('haiku')) return 'haiku'
  return undefined
}

// The alias to run instead of `requested`, or undefined when it is within the
// session's family. A side not known (no model asked, the session on the CLI's
// default) proves no ceiling, so nothing is lowered.
export function clampModel(requested, sessionModel) {
  const asked = modelFamily(requested)
  const ceiling = modelFamily(sessionModel)
  if (!asked || !ceiling || RANK[asked] <= RANK[ceiling]) return undefined
  return ceiling
}

export const ACTIVE_ENV = 'PUPPETEER_ROUTING_ACTIVE'

// The aliases a sub-agent may run, from `env`; undefined = all of them (unset,
// or not a list of strings: one stderr line, like run-dirs.mjs).
export function activeFrom(env) {
  const raw = env[ACTIVE_ENV]
  if (!raw) return undefined
  let list
  try {
    list = JSON.parse(raw)
  } catch (e) {
    console.error(`${ACTIVE_ENV} is not JSON, ignored: ${e.message}`)
    return undefined
  }
  if (!Array.isArray(list) || !list.every((a) => typeof a === 'string')) {
    console.error(`${ACTIVE_ENV} is not a list of aliases, ignored`)
    return undefined
  }
  return list
}

// Where an alias sits for "nearest": Fable above Opus. Only the first three are
// ever written: routing never picks Fable.
const STEP = { haiku: 1, sonnet: 2, opus: 3, fable: 4 }

// The alias to run instead of `requested`: undefined = as asked, null = remove
// `model`. The ceiling first, as clampModel; then, with `active`, an alias not
// in it runs the session's model when that is an id of the same family (by
// name: Fable is not Opus here), else moves to the nearest alias in it at or
// below the ceiling, a tie going up.
export function routeModel(requested, sessionModel, active) {
  const lowered = clampModel(requested, sessionModel)
  if (!active) return lowered
  const runs = lowered ?? String(requested ?? '').trim().toLowerCase()
  if (!(runs in STEP) || active.includes(runs)) return lowered
  const session = String(sessionModel ?? '').trim().toLowerCase()
  if (session.startsWith('claude-') && session.includes(runs)) return null
  const cap = RANK[modelFamily(sessionModel)] ?? RANK.opus
  const near = (a) => [Math.abs(STEP[a] - STEP[runs]), -STEP[a]]
  const [best] = Object.keys(RANK)
    .filter((a) => active.includes(a) && RANK[a] <= cap)
    .sort((a, b) => near(a)[0] - near(b)[0] || near(a)[1] - near(b)[1])
  return best ?? null
}

// `hooks` plus the ceiling's `PreToolUse` hook on `Agent` (and `Task`, its older
// name). `send` writes one control message to the broker. `sessionModel` may be
// a getter: a live session can switch its model (reconfigure.mjs). `active`:
// the aliases that may run (see the top), read once per query.
export function withRoutingCeiling(hooks, sessionModel, send, active = activeFrom(process.env)) {
  const clamp = async (input) => {
    const toolInput = input.tool_input ?? {}
    const to = routeModel(toolInput.model, typeof sessionModel === 'function' ? sessionModel() : sessionModel, active)
    if (to === undefined) return {}
    send({ type: '_puppeteer_routing_clamp', tool_use_id: input.tool_use_id, from: String(toolInput.model).trim(), to: to ?? 'inherit' })
    const { model: _asked, ...rest } = toolInput
    return { hookSpecificOutput: { hookEventName: 'PreToolUse', updatedInput: to === null ? rest : { ...toolInput, model: to } } }
  }
  return { ...hooks, PreToolUse: [...(hooks?.PreToolUse ?? []), { matcher: 'Agent|Task', hooks: [clamp] }] }
}
