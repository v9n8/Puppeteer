import { defineStore } from 'pinia'
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { startListsSync } from '@/lib/listsSync'
import { TRASH_COMMANDS } from '@/lib/trashKinds'
import { NO_STYLE, type ResponseStyle, type ResponseStyleList } from '@/lib/responseStyles'
import { useAppSettingsStore } from '@/stores/appSettings'
import { useProjectsStore } from '@/stores/projects'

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

  /** Move a style to the Trash. */
  async function remove(id: string) {
    await invoke('delete_response_style', { id })
    styles.value = styles.value.filter((s) => s.id !== id)
    // The backend set the defaults that pointed at it back to "No style" (a restore
    // does not bring them back): follow, so the pickers don't show a trashed style
    // until the next reload.
    for (const p of useProjectsStore().projects) {
      if (p.session_defaults.style === id) p.session_defaults.style = NO_STYLE
    }
    const app = useAppSettingsStore()
    if (!app.settings || app.settings.default_style === id) app.refresh().catch(() => {})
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

  return { styles, loaded, load, create, update, remove, restore, restoreSamples }
})
