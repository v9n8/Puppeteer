import { defineStore } from 'pinia'
import { shallowReactive } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { applyChunk, applyRunEvent, createTaskOutputState, type LineBuffer, type TaskOutputState } from '@/lib/taskOutputBuffer'

/**
 * Live output of each running Bash command (backend `run:task_output:{id}`),
 * per run, in memory only. The live-runs store attaches the listener with the
 * run's others and hands it every run event (`observe`), so a command's live
 * block goes when its real result comes. Cleared when the run ends.
 */
export const useRunTaskOutputStore = defineStore('runTaskOutput', () => {
  // Shallow: a buffer is replaced whole on every part, never changed in place.
  const byRun = shallowReactive(new Map<string, TaskOutputState>())

  async function listenTo(runId: string): Promise<UnlistenFn> {
    byRun.set(runId, createTaskOutputState(shallowReactive(new Map<string, LineBuffer>())))
    const unlistenOutput = await listen<unknown>(`run:task_output:${runId}`, (event) => {
      const state = byRun.get(runId)
      if (state) applyChunk(state, event.payload)
    })
    const unlistenDone = await listen<unknown>(`run:done:${runId}`, () => {
      byRun.delete(runId)
    })
    return () => {
      unlistenOutput()
      unlistenDone()
    }
  }

  /** One event of the run's stream (`run:event`). */
  function observe(runId: string, payload: unknown) {
    const state = byRun.get(runId)
    if (state) applyRunEvent(state, payload)
  }

  function liveOf(runId: string, toolUseId: string): LineBuffer | null {
    return byRun.get(runId)?.buffers.get(toolUseId) ?? null
  }

  function forget(runId: string) {
    byRun.delete(runId)
  }

  return { listenTo, observe, liveOf, forget }
})
