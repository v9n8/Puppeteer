// Entry height measurement of the run log (components/StreamLog.vue), which
// feeds its `content-visibility`: `v-entry-size` on each entry wrapper, and a
// width watch on the log's root that drops stale heights. Both stop when the
// log unmounts.
import { onBeforeUnmount, onMounted, type Ref } from 'vue'

export function useEntryHeights(rootEl: Readonly<Ref<HTMLElement | null>>) {
  // An entry may only be skipped off-screen once we know how tall it really is;
  // see the `.stream-entry[data-measured]` rule. Each StreamLog instance has its
  // own ResizeObserver, which measures each entry while it is rendered and records
  // that height on the element itself, so the placeholder it leaves behind is the
  // exact size it occupied — scrollHeight then stays put as entries scroll in and
  // out, and re-reading a long run no longer jumps.
  const measuredHeights = new WeakMap<Element, number>()

  // Skipped entries report their placeholder height, not a new measurement —
  // writing that back would slowly drift the reserved size. Re-measure only what
  // is actually being rendered.
  function isRendering(el: HTMLElement): boolean {
    if (!el.hasAttribute('data-measured')) return true
    if (typeof el.checkVisibility !== 'function') return true
    return el.checkVisibility({ contentVisibilityAuto: true } as CheckVisibilityOptions)
  }

  // Skipping is not free while scrolling: an entry that comes back into view has
  // to be laid out and painted from scratch inside that frame. Scrolling past
  // content that is already laid out costs nothing but a paint — so an entry only
  // earns its keep if it is big enough that NOT holding it laid out is a real
  // saving. Small entries (the one-line tool headers that make up most of a run)
  // stay rendered, which is what keeps scrolling smooth; the rare huge entry (a
  // long diff, a wall of markdown) is still skipped, and that's where the layout
  // cost of a long run actually lives.
  const SKIP_MIN_HEIGHT = 1200

  // Measurements are applied on the next frame, not inside the observer callback:
  // toggling `data-measured` changes the entry's layout (content-visibility), and
  // doing that within the callback makes the browser defer the remaining
  // notifications and log "ResizeObserver loop completed with undelivered
  // notifications".
  const pendingHeights = new Map<HTMLElement, number>()
  let applyFrame = 0

  function applyPendingHeights() {
    applyFrame = 0
    for (const [el, h] of pendingHeights) {
      if (!el.isConnected) continue
      if (h < SKIP_MIN_HEIGHT) {
        // Shrank below the threshold (a tool card collapsed, say): stop
        // skipping it rather than leaving a stale reservation behind.
        el.removeAttribute('data-measured')
        continue
      }
      el.style.setProperty('--stream-entry-h', `${Math.round(h)}px`)
      el.setAttribute('data-measured', '')
    }
    pendingHeights.clear()
  }

  const entrySizeObserver =
    typeof ResizeObserver === 'undefined'
      ? null
      : new ResizeObserver((records) => {
          for (const rec of records) {
            const el = rec.target as HTMLElement
            const h = rec.borderBoxSize?.[0]?.blockSize ?? rec.contentRect.height
            if (h <= 0) continue
            const prev = measuredHeights.get(el)
            if (prev !== undefined && Math.abs(prev - h) < 1) continue
            if (!isRendering(el)) continue
            measuredHeights.set(el, h)
            pendingHeights.set(el, h)
          }
          if (pendingHeights.size && !applyFrame) applyFrame = requestAnimationFrame(applyPendingHeights)
        })

  // Entries mounted by THIS log, so a width change can invalidate their heights.
  const observedEntries = new Set<HTMLElement>()

  const vEntrySize = {
    mounted: (el: HTMLElement) => {
      observedEntries.add(el)
      entrySizeObserver?.observe(el)
    },
    unmounted: (el: HTMLElement) => {
      observedEntries.delete(el)
      pendingHeights.delete(el)
      entrySizeObserver?.unobserve(el)
    },
  }

  // A narrower column re-wraps text, so every measurement taken at the old width
  // is stale — but a skipped entry is never laid out again, so it would keep
  // reserving its old height and resize the moment it scrolls back into view.
  // Drop the measurements on a width change: each entry renders normally until it
  // has been measured again. Debounced, so dragging the split doesn't re-measure
  // on every intermediate pixel.
  let lastWidth = 0
  let invalidateTimer: ReturnType<typeof setTimeout> | undefined
  let widthObserver: ResizeObserver | null = null

  function invalidateMeasurements() {
    pendingHeights.clear()
    for (const el of observedEntries) {
      el.removeAttribute('data-measured')
      measuredHeights.delete(el)
    }
  }

  onMounted(() => {
    const el = rootEl.value
    if (!el || typeof ResizeObserver === 'undefined') return
    lastWidth = el.clientWidth
    widthObserver = new ResizeObserver(() => {
      const w = rootEl.value?.clientWidth ?? 0
      if (!w || Math.abs(w - lastWidth) < 1) return
      lastWidth = w
      clearTimeout(invalidateTimer)
      invalidateTimer = setTimeout(invalidateMeasurements, 150)
    })
    widthObserver.observe(el)
  })

  onBeforeUnmount(() => {
    cancelAnimationFrame(applyFrame)
    widthObserver?.disconnect()
    widthObserver = null
    clearTimeout(invalidateTimer)
    for (const el of observedEntries) entrySizeObserver?.unobserve(el)
    observedEntries.clear()
  })

  return { vEntrySize }
}
