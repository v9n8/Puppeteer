<script setup lang="ts">
// The one selection toolbar of a window (mounted by App.vue, teleported to
// body). Selecting text — or right-clicking a selection — inside a surface
// declared with useSelectionSurface shows a small bar of the buttons that
// surface allows and the feature tree leaves on (lib/selectionSurface). Outside
// every surface, nothing shows. It also hosts the Quote popover (UX-46), opened
// from here or from the row under a turn (StreamLog).
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { Languages, ClipboardCopy, CornerUpLeft, MessagesSquare, Quote, StickyNote } from 'lucide-vue-next'
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow'
import TranslatePopover from '@/components/TranslatePopover.vue'
import QuoteNotePopover from '@/components/QuoteNotePopover.vue'
import { invoke } from '@/lib/tauri'
import { useToast } from '@/composables/useToast'
import { openItemCreateWindow } from '@/lib/itemWindow'
import { anchorFromRange } from '@/lib/quoteAnchor'
import {
  askSideQuoteTarget,
  canAskSideOn,
  canTranslate,
  copyMdText,
  isSelectionExcludedWindow,
  pickSurface,
  pointToolbarPosition,
  scrollMovesSurface,
  selectionActions,
  toolbarPosition,
  type SelectionAction,
} from '@/lib/selectionSurface'
import {
  selectionAskSide,
  selectionBar as bar,
  selectionHost,
  selectionQuoteNote as quoteNote,
  selectionSurfaces,
  selectionTranslation as translation,
  surfaceEls,
  type SelectionSurface,
} from '@/composables/useSelectionSurface'
import { useFeaturesStore } from '@/stores/features'
import { useAppSettingsStore } from '@/stores/appSettings'
import { IS_POPOUT_WINDOW, IS_SESSION_WINDOW } from '@/lib/windowMode'
import { logIgnored } from '@/lib/globalErrors'

const { t } = useI18n()
const { toast } = useToast()
const features = useFeaturesStore()
const appSettings = useAppSettingsStore()

function windowLabel(): string | null {
  try {
    return getCurrentWebviewWindow().label
  } catch {
    return null
  }
}
// App.vue does not mount the bar in the vault window; this guards it anyway.
const excludedWindow = isSelectionExcludedWindow(window.location.search, windowLabel())

const actions = computed<SelectionAction[]>(() => {
  const b = bar.value
  if (!b) return []
  return selectionActions(features.tree, b.surface.allow, {
    excludedWindow,
    hasQuoteTarget: b.quoteTarget !== null,
    hasQuoteMainTarget: b.quoteMainTarget !== null,
    canAskSide: b.askSide !== null,
  })
})

const ICONS = {
  quote: Quote,
  quoteMain: CornerUpLeft,
  askSide: MessagesSquare,
  translate: Languages,
  copyMd: ClipboardCopy,
  saveNote: StickyNote,
} as const

// The main window shows a short "Quote" (the tooltip still names the target);
// a window of its own (file viewer, pop-out) names its target on the button, so
// a quote never lands in a session the user did not mean.
const ownWindow = IS_POPOUT_WINDOW || IS_SESSION_WINDOW
function label(action: SelectionAction): string {
  if (action === 'quote') return ownWindow ? t('selection.quote', { target: bar.value?.quoteTarget?.label ?? '' }) : t('selection.quoteShort')
  return t(`selection.${action}`)
}

function title(action: SelectionAction): string {
  if (action === 'quote') return t('selection.quoteTitle', { target: bar.value?.quoteTarget?.label ?? '' })
  return t(`selection.${action}Title`)
}

// ── Placement ───────────────────────────────────────────────────────────────
// The bar's size is only known once rendered: measure it, then clamp.
const barEl = ref<HTMLElement | null>(null)
const barSize = ref({ width: 0, height: 0 })
const position = computed(() => {
  const b = bar.value
  if (!b) return { x: 0, y: 0 }
  const viewport = { width: window.innerWidth, height: window.innerHeight }
  return b.point
    ? pointToolbarPosition(b.point, barSize.value, viewport)
    : toolbarPosition(b.rect, barSize.value, viewport)
})

watch(actions, () => {
  void nextTick(() => {
    if (barEl.value) barSize.value = { width: barEl.value.offsetWidth, height: barEl.value.offsetHeight }
  })
})

// ── Detection ───────────────────────────────────────────────────────────────
function hide() {
  bar.value = null
}

// The bar for the current selection: under it, or at `point` when it was right-clicked.
function onSelectionEnd(point: { x: number; y: number } | null) {
  const sel = window.getSelection()
  if (!sel || sel.isCollapsed) return hide()
  const text = sel.toString().trim()
  if (text.length < 2) return hide()
  const surface = pickSurface(selectionSurfaces, surfaceEls, sel.anchorNode, sel.focusNode)
  if (!surface) return hide()
  let rect: DOMRect | null = null
  let range: Range | null = null
  try {
    range = sel.getRangeAt(0).cloneRange()
    rect = range.getBoundingClientRect()
  } catch { rect = null }
  if (!rect || (rect.width === 0 && rect.height === 0)) return hide()
  bar.value = {
    surface,
    text,
    range,
    rect: { left: rect.left, top: rect.top, bottom: rect.bottom },
    point,
    quoteTarget: surface.quoteTarget?.() ?? null,
    quoteMainTarget: surface.quoteMainTarget?.() ?? null,
    askSide: canAskSideOn(selectionAskSide.value, surface) ? selectionAskSide.value : null,
    runId: surface.runId?.() ?? null,
  }
  // Warm the translation sidecar now, while the user reaches for the button, so
  // the first translation isn't paying Node/SDK cold-start.
  if (canTranslate(features.tree, surface.allow, excludedWindow)) void invoke('prewarm_translate', { runId: bar.value.runId, source: 'selection' }).catch((err) => logIgnored('translate.prewarm', err))
}

// Left button only: a right-click's mouseup comes after its contextmenu and
// would pull the bar back under the selection. Not while the Quote popover is
// open: a click on its Save would bring the bar back for the selection it quotes.
function onMouseUp(e: MouseEvent) {
  if (e.button === 0 && !quoteNote.value) onSelectionEnd(null)
}

// Right-clicking a selection opens the bar at the pointer instead of the
// webview's menu. Without a bar to show, the system menu shows as usual; an
// element that opened its own menu (preventDefault) keeps it alone. While the
// Quote popover is open, a right-click does nothing here.
function onContextMenu(e: MouseEvent) {
  if (quoteNote.value) return
  if (e.defaultPrevented) return hide()
  onSelectionEnd({ x: e.clientX, y: e.clientY })
  if (bar.value && actions.value.length) e.preventDefault()
}

// The bar is anchored to a viewport rect that scrolling the surface invalidates.
function onScroll(e: Event) {
  const b = bar.value
  if (b && scrollMovesSurface(e.target as Node | null, surfaceEls(b.surface), document)) hide()
}

// ── Actions ─────────────────────────────────────────────────────────────────
// Each handler runs on the selection captured when the bar was shown;
// `mousedown.prevent` on the buttons keeps the selection alive through the click.
async function run(action: SelectionAction) {
  const b = bar.value
  if (!b) return
  const at = position.value
  hide()
  switch (action) {
    case 'quote':
    case 'quoteMain': {
      // The anchor is read off the selection now, before the popover's note
      // field takes the focus.
      const target = action === 'quote' ? b.quoteTarget : b.quoteMainTarget
      if (target) {
        quoteNote.value = {
          surface: b.surface,
          target,
          text: b.text,
          anchor: anchorFromRange(b.range),
          at: { left: at.x, top: at.y, bottom: at.y },
        }
      }
      break
    }
    case 'askSide':
      // The same Quote popover, aimed at a new side chat: the tab is made only
      // when the note is saved, so a cancelled popover leaves nothing behind.
      if (b.askSide) {
        quoteNote.value = {
          surface: b.surface,
          target: askSideQuoteTarget(b.askSide, t('run.sideChat.untitled'), () => toast.error(t('selection.askSideFailed'))),
          text: b.text,
          anchor: anchorFromRange(b.range),
          at: { left: at.x, top: at.y, bottom: at.y },
        }
      }
      break
    case 'translate':
      translation.value = { surface: b.surface, text: b.text, runId: b.runId, ...at }
      break
    case 'copyMd': {
      try {
        await navigator.clipboard.writeText(copyMdText(b.surface.markdownSource?.() ?? [], b.text))
        toast.success(t('selection.copyMdDone'))
      } catch (e) {
        toast.error(t('selection.copyMdFailed', { error: e instanceof Error ? e.message : String(e) }))
      }
      break
    }
    case 'saveNote':
      saveNote(b.surface, b.text)
      break
  }
}

function saveNote(surface: SelectionSurface, text: string) {
  const cap = surface.capture?.()
  void openItemCreateWindow(cap?.context ?? {}, { title: cap?.noteTitle, content: text })
}

// The open popover re-sends its text on a language switch or a retry: switching
// Translate off closes it, so nothing more reaches the model.
const openTranslation = computed(() => {
  const tr = translation.value
  return tr && canTranslate(features.tree, tr.surface.allow, excludedWindow) ? tr : null
})

const defaultTranslateLang = computed(() => appSettings.settings?.translate_target_lang || 'vi')

function closeTranslate() {
  translation.value = null
}

// Saved, the quote goes to the composer and the text it came from is no longer highlighted.
function saveQuote(note: string) {
  const q = quoteNote.value
  quoteNote.value = null
  if (!q) return
  window.getSelection()?.removeAllRanges()
  q.target.append(q.text, q.anchor, note)
}

function closeQuote() {
  quoteNote.value = null
}

onMounted(() => {
  if (excludedWindow) return
  selectionHost.value = { isOn: (id) => features.isOn(id), saveNote }
  window.addEventListener('mouseup', onMouseUp)
  window.addEventListener('contextmenu', onContextMenu)
  document.addEventListener('scroll', onScroll, true)
})
onUnmounted(() => {
  selectionHost.value = null
  window.removeEventListener('mouseup', onMouseUp)
  window.removeEventListener('contextmenu', onContextMenu)
  document.removeEventListener('scroll', onScroll, true)
  hide()
  closeTranslate()
  closeQuote()
})
</script>

<template>
  <Teleport to="body">
    <div
      v-if="bar && actions.length"
      ref="barEl"
      class="fixed z-[65] flex items-center gap-px overflow-hidden rounded-md border border-popover-border bg-card shadow-lg shadow-black/30"
      :style="{ left: position.x + 'px', top: position.y + 'px' }"
    >
      <template v-for="(action, i) in actions" :key="action">
        <span v-if="i > 0" class="h-4 w-px bg-border" />
        <button
          class="inline-flex items-center gap-1 px-2 py-1 text-2xs font-medium hover:bg-accent/60 transition-colors cursor-pointer"
          :class="action === 'translate' ? 'text-primary' : 'text-foreground/80'"
          :title="title(action)"
          @mousedown.prevent
          @click="run(action)"
        >
          <component :is="ICONS[action]" class="h-3 w-3 shrink-0" />
          <span class="max-w-[14rem] truncate">{{ label(action) }}</span>
        </button>
      </template>
    </div>
  </Teleport>

  <TranslatePopover
    v-if="openTranslation"
    :text="openTranslation.text"
    :run-id="openTranslation.runId"
    :x="openTranslation.x"
    :y="openTranslation.y"
    :initial-lang="defaultTranslateLang"
    @close="closeTranslate"
  />

  <QuoteNotePopover
    v-if="quoteNote"
    :text="quoteNote.text"
    :target="quoteNote.target.label"
    :at="quoteNote.at"
    @save="saveQuote"
    @close="closeQuote"
  />
</template>
