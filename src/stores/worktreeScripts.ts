import { defineStore } from 'pinia'
import { ref } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@/lib/tauri'
import {
  CMD_WORKTREE_SCRIPT_RUNS,
  WORKTREE_SCRIPTS_EVENT,
  latestRun,
  upsertRun,
  type ScriptPhase,
  type ScriptRunView,
} from '@/lib/worktreeScripts'

/**
 * Recent worktree setup / cleanup runs (backend list, in memory: empty after a restart),
 * kept current by `worktree-scripts:changed`. Read by the worker card badge and the
 * Processes card; `init()` is idempotent, so each of them calls it.
 */
export const useWorktreeScriptsStore = defineStore('worktreeScripts', () => {
  const runs = ref<ScriptRunView[]>([])
  let starting: Promise<void> | null = null

  function init(): Promise<void> {
    if (!starting) {
      starting = (async () => {
        try {
          await listen<ScriptRunView>(WORKTREE_SCRIPTS_EVENT, (e) => {
            if (e.payload) runs.value = upsertRun(runs.value, e.payload)
          })
        } catch {
          // Outside the Tauri shell (browser dev).
        }
        try {
          const listed = await invoke<ScriptRunView[]>(CMD_WORKTREE_SCRIPT_RUNS)
          // Runs an event already brought win: the event is newer than the list.
          const known = new Set(runs.value.map((r) => r.id))
          runs.value = listed.filter((r) => !known.has(r.id)).reduce(upsertRun, runs.value)
        } catch (e) {
          console.warn('[worktreeScripts] run list failed', e)
        }
      })()
    }
    return starting
  }

  function latestFor(workerId: string, phase: ScriptPhase): ScriptRunView | null {
    return latestRun(runs.value, workerId, phase)
  }

  return { runs, init, latestFor }
})
