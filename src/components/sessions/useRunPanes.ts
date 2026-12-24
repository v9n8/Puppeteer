// Widths of the run screen's resizable panes: the session list (left) and the
// side chat (right). RunView measures its row and the agents panel and provides
// them (provideRunPanes); the rail, its handle and the side chat inject them
// (useRunPanes). The stored width is the user's preference; the width shown is
// that preference fitted to the room left, so shrinking the window narrows the
// panes and growing it shows the stored widths again.
import { computed, inject, provide, type ComponentPublicInstance, type InjectionKey, type Ref } from 'vue'
import { useElementSize } from '@vueuse/core'
import { useListPaneWidth } from '@/composables/useListPaneWidth'
import { SESSION_LIST_PANE, SIDE_CHAT_PANE, fitRunPanes, runPaneMax, type PaneSpec } from '@/lib/runPaneWidths'

const RUN_PANES: InjectionKey<RunPanes> = Symbol('runPanes')

export function provideRunPanes(opts: {
  rowEl: Ref<HTMLElement | null>
  workerEl: Ref<ComponentPublicInstance | null>
  listShown: () => boolean
  chatShown: () => boolean
}) {
  const { width: rowPx } = useElementSize(opts.rowEl)
  // 0 while the agents panel is not rendered.
  const { width: fixedPx } = useElementSize(opts.workerEl, undefined, { box: 'border-box' })

  const listPref = useListPaneWidth(SESSION_LIST_PANE.key, SESSION_LIST_PANE.fallback, { bounds: SESSION_LIST_PANE, cap: () => listMax.value })
  const chatPref = useListPaneWidth(SIDE_CHAT_PANE.key, SIDE_CHAT_PANE.fallback, { bounds: SIDE_CHAT_PANE, cap: () => chatMax.value })
  const fitted = computed(() => fitRunPanes({
    rowPx: rowPx.value,
    fixedPx: fixedPx.value,
    list: opts.listShown() ? listPref.width.value : null,
    chat: opts.chatShown() ? chatPref.width.value : null,
  }))
  const listMax = computed(() => runPaneMax(SESSION_LIST_PANE, rowPx.value, fixedPx.value, fitted.value.chat))
  const chatMax = computed(() => runPaneMax(SIDE_CHAT_PANE, rowPx.value, fixedPx.value, fitted.value.list))

  function pane(spec: PaneSpec, pref: typeof listPref, shownWidth: () => number | null, max: Ref<number>) {
    return {
      width: computed(() => shownWidth() ?? pref.width.value),
      min: spec.min,
      max,
      drag: pref.drag,
      commit: pref.commit,
      reset: pref.reset,
    }
  }
  const api = {
    list: pane(SESSION_LIST_PANE, listPref, () => fitted.value.list, listMax),
    chat: pane(SIDE_CHAT_PANE, chatPref, () => fitted.value.chat, chatMax),
  }
  provide(RUN_PANES, api)
  return api
}

export type RunPanes = ReturnType<typeof provideRunPanes>

export function useRunPanes(): RunPanes {
  const panes = inject(RUN_PANES)
  if (!panes) throw new Error('useRunPanes() outside RunView')
  return panes
}
