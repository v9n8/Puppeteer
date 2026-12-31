// Tells the file viewer when the text file it shows changed on disk (another
// editor, a `git checkout`, an agent). The backend watches the file and emits
// `file_viewer:changed`; window focus re-checks too, because a watcher can miss
// a change while the app sits in the background. Each check re-reads the file
// and compares it with what the viewer shows; nothing reloads by itself.
// No polling: the only triggers are the event and focus.
import { onScopeDispose, readonly, ref, watch, type Ref } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import { useRunsStore } from '@/stores/runs'
import { FILE_VIEWER_CHANGED_EVENT, nextChangedFlag, type CheckTrigger } from '@/lib/diskChange'
import { logIgnored } from '@/lib/globalErrors'

export interface DiskChangeView {
  content: Ref<string>
  truncated: Ref<boolean>
  loading: Ref<boolean>
  reloading: Ref<boolean>
  error: Ref<string | null>
  /** The encoding the viewer chose: the re-read uses it, so a choice never reads as a change. */
  encoding?: Ref<string | null>
}

/** `file()` returns null when nothing should be watched (no file, or not a text file). */
export function useDiskChange(file: () => { projectPath: string; path: string } | null, view: DiskChangeView) {
  const runsStore = useRunsStore()
  const changedOnDisk = ref(false)
  // Bumped on every file switch / unmount, so a late start result is undone.
  let generation = 0
  // Bumped whenever the shown text is replaced, so a check still reading is dropped.
  let checkSeq = 0
  // The canonical path the backend is watching for this viewer.
  let watchedPath: string | null = null
  let unlisten: UnlistenFn | null = null
  let disposed = false

  function stopWatch() {
    if (watchedPath) void invoke('stop_file_viewer_watch', { path: watchedPath }).catch((err) => logIgnored('fileViewer.stopWatch', err))
    watchedPath = null
  }

  watch(
    () => {
      const f = file()
      return f ? `${f.projectPath}\n${f.path}` : ''
    },
    async () => {
      const gen = ++generation
      checkSeq++
      changedOnDisk.value = false
      stopWatch()
      const f = file()
      if (!f) return
      try {
        const path = await invoke<string>('start_file_viewer_watch', { projectPath: f.projectPath, filePath: f.path })
        if (gen === generation) watchedPath = path
        else void invoke('stop_file_viewer_watch', { path }).catch((err) => logIgnored('fileViewer.stopStaleWatch', err))
      } catch {
        // The file is gone or cannot be watched. Nothing to show for it: the
        // focus re-check still runs.
      }
    },
    { immediate: true },
  )

  async function check(trigger: CheckTrigger) {
    const f = file()
    if (!f || view.loading.value || view.reloading.value || view.error.value) return
    const seq = checkSeq
    const read = await runsStore.readProjectFile(f.projectPath, f.path, view.encoding?.value).catch(() => null)
    if (disposed || seq !== checkSeq || view.loading.value || view.reloading.value) return
    const shown = { content: view.content.value, truncated: view.truncated.value }
    changedOnDisk.value = nextChangedFlag(changedOnDisk.value, shown, read, trigger)
  }

  listen<{ path: string }>(FILE_VIEWER_CHANGED_EVENT, (e) => {
    if (watchedPath && e.payload?.path === watchedPath) void check('event')
  })
    .then((off) => {
      if (disposed) off()
      else unlisten = off
    })
    .catch(() => { /* outside the Tauri shell */ })

  const onFocus = () => void check('focus')
  window.addEventListener('focus', onFocus)

  onScopeDispose(() => {
    disposed = true
    generation++
    unlisten?.()
    window.removeEventListener('focus', onFocus)
    stopWatch()
  })

  /** Call after the viewer replaced its text with the disk's (a reload, or its own save). */
  function clearDiskChange() {
    checkSeq++
    changedOnDisk.value = false
  }

  return { changedOnDisk: readonly(changedOnDisk), clearDiskChange }
}
