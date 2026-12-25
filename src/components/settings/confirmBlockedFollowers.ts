// Before Settings › Defaults for new sessions saves a new engine or default model:
// the impact dialog names the projects that follow it but whose own model list
// turns it off, so the user decides before anything is written.
import { useI18n } from 'vue-i18n'
import { useImpactConfirm } from '@/composables/useImpactConfirm'
import { useProjectsStore } from '@/stores/projects'
import { useModelCatalogStore } from '@/stores/modelCatalog'
import { FOLLOWED_MODEL_KEYS, followerNoticePlan } from '@/lib/globalDefaultWarning'
import type { DefaultSettings } from '@/lib/composerChips'

/** Call during setup; the returned function says whether a save of `keys` may go on. */
export function useConfirmBlockedFollowers() {
  const { t } = useI18n()
  const { confirmImpact } = useImpactConfirm()
  const projects = useProjectsStore()
  const modelCatalog = useModelCatalogStore()

  return async function confirmBlockedFollowers(keys: readonly string[], settings: DefaultSettings): Promise<boolean> {
    if (!keys.some((k) => FOLLOWED_MODEL_KEYS.includes(k))) return true
    const r = await confirmImpact({
      preview: async () => {
        // The one round trip, only while the project list is not loaded yet.
        if (!projects.projects.length) await projects.fetchProjects()
        return followerNoticePlan(projects.projects, settings, (id) => modelCatalog.enabledFor(id), keys)
      },
      // The dialog only asks: the caller writes the settings.
      apply: async () => undefined,
      opLabel: t('impactModel.op.globalDefault'),
    })
    return r.status === 'applied' || r.status === 'empty'
  }
}
