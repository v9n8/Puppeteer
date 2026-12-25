// Saving a global engine or default model (Settings › Defaults for new sessions)
// carries every project that follows it; a project whose own model list
// (Project › Model) turns the new model off would then refuse a new session, so
// the save asks first (followerNoticePlan). Pure, so tests cover it.
import { composerDefaults, type DefaultSettings, type ProjectSessionDefaults } from './composerChips.ts'
import { isModelOff, type EnabledModels } from './enabledModels.ts'
import type { ImpactItem, ImpactPlan } from './impactPlan.ts'

const ENGINES = ['claude', 'codex']

/** The settings keys whose change can block a following project. */
export const FOLLOWED_MODEL_KEYS = ['default_engine', 'claude_model', 'codex_model']

interface ProjectRow {
  id: string
  name: string
  session_defaults?: ProjectSessionDefaults | null
}

/**
 * Projects that take their engine or that engine's model from one of the
 * global `changed` keys and whose resolved (engine, model) is off in their own
 * list, so a new session there is refused. Only those keys: a project already
 * blocked through another default is not "following this default". `enabledFor`
 * gives a project's list (Settings' narrowed by its own). Projects in the Trash
 * are not passed in.
 */
export function blockedFollowers(
  projects: readonly ProjectRow[],
  settings: DefaultSettings,
  enabledFor: (projectId: string) => EnabledModels,
  changed: readonly string[],
): { id: string; name: string }[] {
  return projects
    .filter((p) => {
      const own = p.session_defaults
      const d = composerDefaults({ settings, project: own })
      const engine = d.engine as 'claude' | 'codex'
      const followsEngine = !ENGINES.includes(own?.engine?.trim() ?? '')
      const ownModel = engine === 'codex' ? own?.model_codex : own?.model_claude
      const followsModel = !ownModel?.trim()
      const reached = (followsEngine && changed.includes('default_engine')) || (followsModel && changed.includes(`${engine}_model`))
      return reached && isModelOff(engine, d.models[engine], enabledFor(p.id))
    })
    .map((p) => ({ id: p.id, name: p.name }))
}

/**
 * The impact plan shown before such a save (useImpactConfirm): one notice per
 * blocked follower. The dialog writes nothing itself, so there is no fingerprint;
 * the save that follows is the plain settings write.
 */
export function followerNoticePlan(
  projects: readonly ProjectRow[],
  settings: DefaultSettings,
  enabledFor: (projectId: string) => EnabledModels,
  changed: readonly string[],
): ImpactPlan {
  const blocked = new Set(blockedFollowers(projects, settings, enabledFor, changed).map((p) => p.id))
  const items: ImpactItem[] = projects
    .filter((p) => blocked.has(p.id))
    .map((p) => {
      const d = composerDefaults({ settings, project: p.session_defaults })
      return {
        kind: 'project',
        id: p.id,
        label: p.name,
        project_id: p.id,
        action: { type: 'notice', reason_key: 'impactModel.followerBlockedReason' },
        detail_key: 'impactModel.followerBlocked',
        params: { model: d.models[d.engine as 'claude' | 'codex'] },
      }
    })
  return {
    op: 'global_default_model',
    target_label: FOLLOWED_MODEL_KEYS.filter((k) => changed.includes(k)).map((k) => settings[k as keyof DefaultSettings] ?? '').join(', '),
    items,
    blocked: false,
    fingerprint: '',
    restore_note: false,
  }
}
