<script setup lang="ts">
// A text file past the 2 MiB read (up to 1 GiB), read-only. The backend
// indexes its lines once (`file_index_lines`); only the rows in view (± an
// overscan) are read (`file_read_lines`) and rendered, absolutely placed in a
// spacer as tall as the file. Tail (on by default for .log / .out) polls the
// index every second, reads what was added and follows the end while the view
// is at the bottom; a cut / replaced file is read again from the start. A
// failed tick keeps the text and Tail, shows the error and retries.
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Button } from '@/components/ui'
import { invoke } from '@/lib/tauri'
import { formatSize } from '@/lib/formatSize'
import {
  MAX_SCROLL_PX, charIndex, missingRanges, scrollTopFor, scrollWindow, tailByDefault, tailStep, trimLineCache, type Stat,
} from '@/lib/largeText'
import { backendErrorText } from '@/lib/backendError'
import { useFileViewer } from '../context'

interface IndexInfo {
  line_count: number
  size: number
  mtime_ms: number
  encoding: string
  detected: string
  bom: boolean
  built: number
}
interface LineText {
  text: string
  cut: boolean
}
interface LineRange {
  lines: LineText[]
  line_count: number
  size: number
}

const TAIL_MS = 1000
const OVERSCAN = 50
const MAX_CACHED_LINES = 2000
// Before the body is laid out (clientHeight 0): enough rows for a tall window.
const DEFAULT_VIEWPORT = 800

const ctx = useFileViewer()
const { t } = useI18n()

const info = ref<IndexInfo | null>(null)
const lines = shallowRef(new Map<number, LineText>())
const tail = ref(false)
/** The index could not be read: nothing to show. */
const error = ref<string | null>(null)
/** A later read failed: a Tail tick (retried next tick) or a page of lines (retried on the next scroll). The text stays. */
const notice = ref<{ text: string; tail: boolean } | null>(null)
const scrollTop = ref(0)
const viewport = ref(DEFAULT_VIEWPORT)

const rowH = computed(() => Math.ceil(ctx.fontSize.value * 1.5))
const lineCount = computed(() => info.value?.line_count ?? 0)
const win = computed(() => scrollWindow({
  scrollTop: scrollTop.value, viewport: viewport.value, rowH: rowH.value, lineCount: lineCount.value, overscan: OVERSCAN,
}))
const gutterWidth = computed(() => `calc(${Math.max(String(lineCount.value).length, 2)}ch + 1.25rem)`)
const rows = computed(() => {
  const out: Array<{ n: number; line: LineText | null; mark: [string, string, string] | null }> = []
  for (let n = win.value.first; n < win.value.last; n++) {
    const line = lines.value.get(n) ?? null
    out.push({ n, line, mark: line ? marked(n, line.text) : null })
  }
  return out
})

// Bumped per open / unmount: an index reply for an older open is dropped.
let gen = 0
// Unmounted: no more reads (a page read queued behind one in flight included).
let disposed = false
// Bumped whenever the line cache is emptied or cut (open, Tail reset / growth): a
// page read sent before that would put old lines back.
let epoch = 0
// Index calls of open() in flight: Tail ticks wait for them (one index call at a time).
let opening = 0
let timer: ReturnType<typeof setInterval> | undefined
let ticking = false
let fetching = false
let fetchAgain = false
let prev: Stat | null = null
// The view sits at the end: Tail keeps it there as lines come in.
let following = false

const args = () => ({ projectPath: ctx.projectPath.value, filePath: ctx.curPath.value, encoding: ctx.encodingChoice.value })
const stat = (i: IndexInfo): Stat => ({ size: i.size, mtimeMs: i.mtime_ms, lineCount: i.line_count, built: i.built })

function apply(i: IndexInfo) {
  info.value = i
  prev = stat(i)
  ctx.encodingInUse.value = i.encoding
  ctx.encodingDetected.value = i.detected
}

function setLines(next: Map<number, LineText>) {
  lines.value = next
}

/** Empty (or cut) the line cache: page reads still on their way are dropped. */
function dropLines(next = new Map<number, LineText>()) {
  epoch++
  setLines(next)
}

async function fetchVisible() {
  if (disposed) return
  if (fetching) { fetchAgain = true; return }
  fetching = true
  const e = epoch
  const has = (i: number) => lines.value.has(i)
  try {
    let holes = missingRanges(win.value.first, win.value.last, has)
    while (holes.length) {
      const [from, to] = holes[0]
      const r = await invoke<LineRange>('file_read_lines', { ...args(), from, count: to - from })
      if (e !== epoch || disposed) return
      // A good read clears an older page-read error (a Tail error waits for its next tick).
      if (notice.value && !notice.value.tail) notice.value = null
      // Fewer lines than indexed: the file shrank, the next index call catches up.
      if (!r.lines.length) break
      const next = new Map(lines.value)
      r.lines.forEach((l, k) => next.set(from + k, l))
      setLines(next)
      holes = missingRanges(win.value.first, win.value.last, has)
    }
    const drop = trimLineCache(lines.value.keys(), win.value.first, win.value.last, MAX_CACHED_LINES)
    if (drop.length) {
      const next = new Map(lines.value)
      for (const k of drop) next.delete(k)
      setLines(next)
    }
  } catch (err) {
    if (e === epoch) notice.value = { text: backendErrorText(err, t), tail: false }
  } finally {
    fetching = false
    if (fetchAgain && !disposed) { fetchAgain = false; void fetchVisible() }
  }
}

function scrollTo(top: number) {
  scrollTop.value = top
  const el = ctx.viewerBodyEl.value
  if (el) el.scrollTop = top
}

function scrollToEnd() {
  following = true
  const end = Math.max(0, Math.min(lineCount.value * rowH.value, MAX_SCROLL_PX) - viewport.value)
  scrollTop.value = end
  // The real box clamps this to its end; its scroll event then sets the exact position.
  const el = ctx.viewerBodyEl.value
  if (el) el.scrollTop = el.scrollHeight
}

/** Put `line` (0-based) a third down the view. */
function jumpTo(line: number) {
  following = false
  const box = { viewport: viewport.value, rowH: rowH.value, lineCount: lineCount.value }
  scrollTo(scrollTopFor(Math.max(0, line - Math.floor(viewport.value / rowH.value / 3)), box))
}

function onScroll() {
  const el = ctx.viewerBodyEl.value
  if (!el) return
  scrollTop.value = el.scrollTop
  viewport.value = el.clientHeight || DEFAULT_VIEWPORT
  following = el.scrollTop + el.clientHeight >= el.scrollHeight - 2 * rowH.value
}

function stopTimer() {
  if (timer !== undefined) clearInterval(timer)
  timer = undefined
}
function startTimer() {
  stopTimer()
  timer = setInterval(() => void tick(), TAIL_MS)
}

async function open(resetTail: boolean) {
  const g = ++gen
  stopTimer()
  dropLines()
  // Another encoding keeps the old line count meanwhile: the spacer keeps its
  // height, so the webview does not clamp the scroll position to the top.
  if (resetTail) info.value = null
  prev = null
  error.value = null
  notice.value = null
  if (resetTail) tail.value = tailByDefault(ctx.curPath.value)
  opening++
  try {
    const i = await invoke<IndexInfo>('file_index_lines', args())
    if (g !== gen) return
    apply(i)
  } catch (e) {
    if (g !== gen) return
    info.value = null
    error.value = backendErrorText(e, t)
  } finally {
    opening--
  }
  // A failed open under Tail is retried by the ticks (a log locked for a moment).
  if (tail.value) startTimer()
  if (!info.value) return
  await nextTick()
  if (g !== gen) return
  const line = ctx.scrollLine.value
  if (line) {
    ctx.scrollLine.value = null
    jumpTo(line - 1)
  } else if (tail.value) {
    scrollToEnd()
  } else if (resetTail) {
    // A new file starts at the top; another encoding keeps the place.
    scrollTo(0)
  }
  void fetchVisible()
}

async function tick() {
  if (ticking || opening) return
  ticking = true
  const g = gen
  try {
    const i = await invoke<IndexInfo>('file_index_lines', args())
    if (g !== gen) return
    notice.value = null
    error.value = null
    const step = prev ? tailStep(prev, stat(i)) : 'reset'
    if (step === 'same') return
    if (step === 'reset') {
      dropLines()
    } else if (prev) {
      // The old last line may have grown too.
      const next = new Map(lines.value)
      for (const k of next.keys()) if (k >= prev.lineCount - 1) next.delete(k)
      dropLines(next)
    }
    apply(i)
    await nextTick()
    if (g !== gen) return
    if (following) scrollToEnd()
    void fetchVisible()
  } catch (e) {
    if (g === gen) notice.value = { text: backendErrorText(e, t), tail: true }
  } finally {
    ticking = false
  }
}

watch(tail, (on) => {
  // Off stops polling even when the first open failed (its ticks were retrying it).
  if (!on) {
    stopTimer()
    return
  }
  startTimer()
  if (!info.value) return
  scrollToEnd()
  void fetchVisible()
})
watch(win, () => void fetchVisible())
watch(ctx.loadSeq, () => void open(true))
watch(ctx.encodingChoice, () => void open(false))
watch(ctx.largeFind.target, (m) => {
  if (!m) return
  jumpTo(m.line)
  void fetchVisible()
})

let scrollEl: HTMLElement | null = null
onMounted(() => {
  scrollEl = ctx.viewerBodyEl.value
  scrollEl?.addEventListener('scroll', onScroll, { passive: true })
  if (scrollEl?.clientHeight) viewport.value = scrollEl.clientHeight
  void open(true)
})
onUnmounted(() => {
  disposed = true
  gen++
  stopTimer()
  scrollEl?.removeEventListener('scroll', onScroll)
})

/** The row's text split around the find target, when the target is on it. */
function marked(n: number, text: string): [string, string, string] | null {
  const m = ctx.largeFind.target.value
  if (!m || m.line !== n) return null
  const a = charIndex(text, m.column)
  const b = a + m.length
  return [text.slice(0, a), text.slice(a, b), text.slice(b)]
}
</script>

<template>
  <!-- Left out of the page find (.search-skip): the backend searches the file; the strip is chrome. -->
  <div class="search-skip font-mono text-foreground/90" :style="{ fontSize: ctx.fontSize.value + 'px' }">
    <div class="sticky top-0 z-[1] flex items-center gap-2 border-b border-border bg-card px-3 py-1 font-sans text-2xs text-muted-foreground">
      <span v-if="info" class="tabular-nums shrink-0">{{ t('files.viewer.largeInfo', { lines: info.line_count.toLocaleString(), size: formatSize(info.size) }, info.line_count) }}</span>
      <span v-if="notice" class="text-destructive truncate" :title="notice.text">{{ notice.tail ? t('files.viewer.tailError') : t('files.viewer.readError') }}: {{ notice.text }}</span>
      <Button
        variant="ghost"
        size="xs"
        class="ml-auto shrink-0"
        :class="{ 'bg-primary/15 text-primary': tail }"
        :aria-pressed="tail"
        @click="tail = !tail"
      >{{ t('files.viewer.tail') }}</Button>
    </div>
    <p v-if="error" class="p-4 text-xs text-destructive break-all">{{ error }}</p>
    <div v-else class="relative" :style="{ height: win.height + 'px' }">
      <div
        v-for="r in rows"
        :key="r.n"
        :data-line="r.n + 1"
        class="absolute left-0 flex min-w-max"
        :style="{ top: win.top + (r.n - win.first) * rowH + 'px', height: rowH + 'px', lineHeight: rowH + 'px' }"
      >
        <span
          class="sticky left-0 select-none text-right tabular-nums shrink-0 pr-3 pl-2 border-r border-border bg-card text-muted-foreground"
          :style="{ width: gutterWidth }"
        >{{ r.n + 1 }}</span>
        <span v-if="r.line" class="px-3 whitespace-pre">
          <template v-if="r.mark">{{ r.mark[0] }}<mark class="bg-primary/30 text-inherit">{{ r.mark[1] }}</mark>{{ r.mark[2] }}</template>
          <template v-else>{{ r.line.text || ' ' }}</template>
          <span v-if="r.line.cut" class="text-muted-foreground" :title="t('files.viewer.lineCut')">…</span>
        </span>
      </div>
    </div>
  </div>
</template>
