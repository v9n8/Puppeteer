// Zen mode wiring for RunLogPane: which entries each log hides (lib/zenEntries,
// plus the repeats of the hooks-off notice, lib/hooksOffNotice),
// the ⌘F notice for matches in hidden steps, the reading position kept across
// a flip, and the shortcut (lib/keymap ZEN_ACTION).
//
// The shortcut is matched here, in each window's own keydown, not by a native
// menu item: menu clicks reach the main window only, so a pop-out would flip
// the main window's log. A window gets the key only while it has the focus.
import { computed, nextTick, onBeforeUnmount, onMounted, watch } from 'vue'
import { IS_MAC, effectiveKeymap } from '@/lib/appMenu'
import { isImeKey } from '@/lib/imeKey'
import { withHooksOffRepeats } from '@/lib/hooksOffNotice'
import { ZEN_ACTION, matchesAccelerator } from '@/lib/keymap'
import type { StreamEntry } from '@/lib/streamEvents'
import { pickZenAnchor, sameIndexSet, zenFindReveal, zenHiddenSet, zenVisible, type ZenAnchorItem } from '@/lib/zenEntries'
import { useUILayoutStore } from '@/stores/uiLayout'
import { useRunSession } from './useRunSession'

const EMPTY: ReadonlySet<number> = new Set()

export function useZenMode() {
  const {
    historyEntries, liveEntries, currentStatus, isViewingHistory, runFind, findOpen,
    historyEl, outputEl, stickToBottom, historyAwayFromBottom,
  } = useRunSession()
  const uiLayout = useUILayoutStore()
  const query = computed(() => (findOpen.value ? runFind.query.value : ''))

  // Lazy: a pane's sets are computed only while its StreamLog reads them.
  function zenFor(entries: () => readonly StreamEntry[], running: () => boolean) {
    const hidden = computed(() => (uiLayout.zen ? zenHiddenSet(entries(), running()) : EMPTY))
    const reveal = computed(() =>
      hidden.value.size ? zenFindReveal(entries(), hidden.value, query.value, runFind.caseSensitive.value) : EMPTY,
    )
    // What StreamLog hides: a hidden step holding the query shows while the query is on.
    const shown = computed(() => (reveal.value.size ? zenVisible(hidden.value, reveal.value) : hidden.value))
    return { reveal, shown }
  }
  const history = zenFor(() => historyEntries.value, () => false)
  const live = zenFor(() => liveEntries.value, () => currentStatus.value === 'running')
  const pane = () => (isViewingHistory.value ? history : live)

  // Repeats of the hooks-off notice hide whatever the Zen state, and ⌘F never reveals them.
  const historyZenHidden = computed(() => withHooksOffRepeats(history.shown.value, historyEntries.value))
  const liveZenHidden = computed(() => withHooksOffRepeats(live.shown.value, liveEntries.value))
  /** Hidden steps of the pane on screen that hold the ⌘F query (they are shown meanwhile). */
  const zenFindCount = computed(() => (uiLayout.zen ? pane().reveal.value.size : 0))

  // Flipping Zen or a real change of the revealed steps changes what find sees:
  // search again, keeping the current match. Not on every streamed entry (the
  // sets are rebuilt then), which would jump back to the first match.
  watch(
    () => [uiLayout.zen, pane().reveal.value] as const,
    ([zen, reveal], [wasZen, wasReveal]) => {
      // Before the render ('pre'), so the current match is noted while its node is still there.
      if (zen !== wasZen || !sameIndexSet(reveal, wasReveal)) runFind.refreshKeep()
    },
  )

  // The log's top-level entries (not the ones of a log nested in a card).
  function entryBoxes(el: HTMLElement): ZenAnchorItem[] {
    const viewTop = el.getBoundingClientRect().top
    const items: ZenAnchorItem[] = []
    for (const node of el.querySelectorAll<HTMLElement>('[data-entry]')) {
      if (node.parentElement?.closest('[data-entry]') || !node.getClientRects().length) continue
      const r = node.getBoundingClientRect()
      items.push({ index: Number(node.dataset.entry), top: r.top - viewTop, bottom: r.bottom - viewTop })
    }
    return items
  }

  // Keep the reading position: before the DOM changes ('pre'), note the first
  // entry in view that stays shown; after, put it back at the same offset. A
  // log following its end stays at the end.
  watch(
    () => uiLayout.zen,
    () => {
      const el = isViewingHistory.value ? historyEl.value : outputEl.value
      if (!el) return
      const atEnd = isViewingHistory.value ? !historyAwayFromBottom.value : stickToBottom.value
      // The computed sets already follow the new state; the DOM does not yet.
      const anchor = atEnd ? null : pickZenAnchor(entryBoxes(el), 0, pane().shown.value)
      void nextTick(() => {
        if (atEnd) {
          el.scrollTop = el.scrollHeight
          return
        }
        if (!anchor) return
        const now = entryBoxes(el).find((it) => it.index === anchor.index)
        if (now) el.scrollTop += now.top - anchor.delta
      })
    },
    { flush: 'pre' },
  )

  function onKeydown(e: KeyboardEvent) {
    if (e.defaultPrevented || isImeKey(e)) return
    const accel = effectiveKeymap().get(ZEN_ACTION)
    if (!accel || !matchesAccelerator(e, accel, IS_MAC)) return
    e.preventDefault()
    uiLayout.toggleZen()
  }
  onMounted(() => window.addEventListener('keydown', onKeydown))
  onBeforeUnmount(() => window.removeEventListener('keydown', onKeydown))

  return { historyZenHidden, liveZenHidden, zenFindCount }
}
