// The toast after a catalog scan cleared project default models the CLI no longer
// offers (src-tauri/src/commands/models/project_defaults.rs): "N projects now use
// the app's default model". Main window only (App.vue), so it shows once however
// many windows are open; the projects reload so an open project page shows it.
import { onBeforeUnmount } from 'vue'
import { useI18n } from 'vue-i18n'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { useToast } from '@/composables/useToast'
import { useProjectsStore } from '@/stores/projects'
import { PROJECT_DEFAULTS_REPAIRED_EVENT, parseRepaired, repairedNames } from '@/lib/projectDefaultsRepaired'

/** Long enough to read a list of project names. */
const DURATION_MS = 8000

/** Returns the start: call it once the main window is mounted. */
export function useProjectDefaultsRepairedToast(): () => Promise<void> {
  const { t } = useI18n()
  const { toast } = useToast()
  const projects = useProjectsStore()
  let unlisten: UnlistenFn | null = null

  function onRepaired(payload: unknown) {
    const repaired = parseRepaired(payload)
    if (!repaired || repaired.projects.length === 0) return
    const n = repaired.projects.length
    const engine = repaired.engine === 'codex' ? 'Codex' : 'Claude'
    toast.info(t('modelSource.projectDefaultsRepaired', { n, engine, names: repairedNames(repaired) }, n), DURATION_MS)
    // `fetchProjects` keeps its own error state.
    void projects.fetchProjects()
  }

  onBeforeUnmount(() => unlisten?.())

  return async () => {
    try {
      unlisten = await listen(PROJECT_DEFAULTS_REPAIRED_EVENT, (event) => onRepaired(event.payload))
    } catch {
      // Outside the Tauri shell (browser dev): no backend scans to hear.
    }
  }
}
