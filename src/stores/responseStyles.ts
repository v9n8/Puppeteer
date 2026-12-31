import { defineStore } from 'pinia'
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { startListsSync } from '@/lib/listsSync'
import { TRASH_COMMANDS } from '@/lib/trashKinds'
import type { ImpactPlan } from '@/lib/impactPlan'
import type { ResponseStyle, ResponseStyleList } from '@/lib/responseStyles'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useProjectsStore } from '@/stores/projects'
import { logIgnored } from '@/lib/globalErrors'

/**
 * Response styles (UX-17, UX-36): every style is a row, the samples too.
 * `styles` holds the global ones plus, after `load(projectId)`, that project's own.
 */
export const useResponseStylesStore = defineStore('responseStyles', () => {
  const styles = ref<ResponseStyle[]>([])
  const loaded = ref(false)
  // The project of the last load: a change made elsewhere re-reads the same view.
  let loadedProject: string | null = null

  // One listener per window for the store's lifetime (lib/listsSync.ts).
  void startListsSync(listen, 'response_styles', async () => {
    if (loaded.value) await load(loadedProject)
  })

  async function load(projectId?: string | null): Promise<ResponseStyleList> {
    loadedProject = projectId ?? null
    const list = await invoke<ResponseStyleList>('list_response_styles', { projectId: projectId ?? null })
    styles.value = list.styles
    loaded.value = true
    return list
  }

  async function create(input: { projectId?: string | null; name: string; description: string; body: string }) {
    const style = await invoke<ResponseStyle>('create_response_style', {
      projectId: input.projectId ?? null,
      name: input.name,
      description: input.description,
      body: input.body,
    })
    styles.value = [...styles.value, style]
    return style
  }

  async function update(id: string, input: { name: string; description: string; body: string }) {
    const style = await invoke<ResponseStyle>('update_response_style', { id, ...input })
    styles.value = styles.value.map((s) => (s.id === id ? style : s))
    return style
  }

  /** What moving style `id` to the Trash changes (the impact dialog shows it first). */
  function previewRemove(id: string) {
    return invoke<ImpactPlan>('preview_delete_response_style', { id })
  }

  /** Move a style to the Trash. `expectedFingerprint`: the previewed plan's; a plan that changed since writes nothing. */
  async function remove(id: string, expectedFingerprint?: string) {
    const plan = await invoke<ImpactPlan>('delete_response_style', { id, expectedFingerprint: expectedFingerprint ?? null })
    styles.value = styles.value.filter((s) => s.id !== id)
    // The backend cleared the defaults that pointed at it (a project's now follows
    // the global default; a restore does not bring them back): follow, so the
    // pickers don't show a trashed style until the next reload.
    for (const p of useProjectsStore().projects) {
      if (p.session_defaults.style === id) p.session_defaults.style = null
    }
    const app = useAppSettingsStore()
    if (!app.settings || app.settings.default_style === id) app.refresh().catch((err) => logIgnored('responseStyles.settings', err))
    return plan
  }

  /** Take a style out of the Trash (the Undo of `remove`) and re-read the list. */
  async function restore(id: string) {
    await invoke(TRASH_COMMANDS.restore, { kind: 'response_style', id })
    await load(loadedProject)
  }

  /** Put back the deleted samples; returns them. */
  async function restoreSamples() {
    const restored = await invoke<ResponseStyle[]>('restore_builtin_styles')
    if (restored.length) {
      styles.value = [...restored, ...styles.value].sort(
        (a, b) => Number(a.project_id !== null) - Number(b.project_id !== null) || a.position - b.position,
      )
    }
    return restored
  }

  return { styles, loaded, load, create, update, previewRemove, remove, restore, restoreSamples }
})
