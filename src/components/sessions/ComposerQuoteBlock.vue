<script setup lang="ts">
// The Quote card above the composer (V3-33): the quotes that go ahead of the
// message, one row each, in a list that scrolls inside the card; a row, and the
// jump button beside it, leads to the quoted message or file (UR-29), or to the
// side chat answer a quote was brought back from. The card folds,
// "Remove all" clears it, and its top handle sizes the list on its own,
// apart from the composer's handle. A dragged height and the folded state are
// kept only until the message is sent, the quotes are gone or the session
// changes; this component is mounted only while quotes exist, so it starts
// fresh each time the list goes empty.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronDown, ChevronRight, CornerDownRight, History, LocateFixed, Pencil, Quote, Unlink, X } from 'lucide-vue-next'
import { useConfirm } from '@/composables/useConfirm'
import { isImeKey } from '@/lib/imeKey'
import { isBlankNote, quoteSourceLabel, type DraftQuote, type DraftQuoteLink } from '@/lib/quote'
import { clampQuoteListHeight, defaultQuoteListHeight, maxListHeight, stepQuoteListHeight, type QuoteListBox } from '@/lib/quoteBlockHeight'
import QuoteExcerpt from '../QuoteExcerpt.vue'

const props = defineProps<{
  quotes: DraftQuote[]
  /** Where each quote leads when its row is clicked (UR-29), by quote id. */
  links: Map<string, DraftQuoteLink>
  runId: string | null
  /** True while the message is being sent: remove and note edits are locked. */
  sending: boolean
}>()
const emit = defineEmits<{
  remove: [id: string]
  setNote: [id: string, note: string]
  follow: [link: DraftQuoteLink]
}>()

const { t } = useI18n()
const { confirm } = useConfirm()

// One arrow-key step and the shortest the list goes; the default height comes
// from the rows as drawn (UR-59), since a row with a note is taller than this.
const ROW_PX = 38

const rootEl = ref<HTMLElement | null>(null)
const listEl = ref<HTMLElement | null>(null)
const userHeight = ref<number | null>(null)
const collapsed = ref(false)
const conversationPx = ref(480)
const dragging = ref(false)
const rowsBox = ref<QuoteListBox | null>(null)

const withNotes = computed(() => props.quotes.filter((q) => q.note?.trim()).length)
const multiple = computed(() => props.quotes.length > 1)
const defaultHeight = computed(() => defaultQuoteListHeight(rowsBox.value, ROW_PX, conversationPx.value))
const listHeight = computed(() =>
  userHeight.value == null ? defaultHeight.value : clampQuoteListHeight(userHeight.value, ROW_PX, conversationPx.value),
)
// The separator's range: the bounds its drag and keys clamp to, rounded as the
// clamped height is.
const listMax = computed(() => Math.round(maxListHeight(ROW_PX, conversationPx.value)))

function fileLabel(q: DraftQuote): string {
  return q.kind === 'file' ? quoteSourceLabel(q) : ''
}

// A row that leads somewhere is a button, like the cards on a sent message; its
// tooltip says where, or why it leads nowhere, above the full excerpt.
function linkOf(q: DraftQuote): DraftQuoteLink | null {
  const link = props.links.get(q.id)
  return link && link.to !== 'none' ? link : null
}
type MissingReason = Extract<DraftQuoteLink, { to: 'none' }>['reason']
// Why a row leads nowhere, said beside it (the tooltip has the long form).
function missing(q: DraftQuote): MissingReason {
  const link = props.links.get(q.id)
  return link?.to === 'none' ? link.reason : null
}
function reasonText(reason: MissingReason): string {
  return reason === 'notLoaded' ? t('run.quotes.sourceNotLoaded')
    : reason === 'gone' ? t('streamLog.quotes.sourceGone')
    : reason === 'popout' ? t('run.sideChat.errors.popout')
    : ''
}
function rowTitle(q: DraftQuote): string {
  const link = props.links.get(q.id)
  const head = !link ? ''
    : link.to === 'message' || link.to === 'sideChat' ? t('streamLog.quotes.goToSource')
    : link.to === 'file' ? `${t('streamLog.quotes.openFile')}: ${fileLabel(q)}`
    : reasonText(link.reason)
  return head ? `${head}\n${q.excerpt}` : q.excerpt
}
// The jump button's name: the same for a disabled one, whose tooltip says why.
function jumpLabel(q: DraftQuote): string {
  return q.kind === 'file' ? t('streamLog.quotes.openFile') : t('streamLog.quotes.goToSource')
}
function follow(q: DraftQuote) {
  const link = linkOf(q)
  if (link) emit('follow', link)
}

// The conversation area is the Session frame (the grid that holds the
// conversation, files, status, composer) minus the composer; the list's own
// height is added back so growing the list does not shrink its own limit.
// The composer's parent is only its grid cell, so it cannot stand for the frame.
let observer: ResizeObserver | null = null
function measureRows() {
  const ol = listEl.value
  if (!ol) return
  const lis = [...ol.children].filter((n): n is HTMLElement => n instanceof HTMLLIElement)
  const rows = lis.map((li) => li.offsetHeight)
  const gap = lis.length > 1 ? lis[1].offsetTop - lis[0].offsetTop - lis[0].offsetHeight : 0
  const cs = getComputedStyle(ol)
  const box = { rows, gap, padTop: parseFloat(cs.paddingTop) || 0, padBottom: parseFloat(cs.paddingBottom) || 0 }
  const old = rowsBox.value
  if (old && old.gap === box.gap && old.padTop === box.padTop && old.padBottom === box.padBottom
    && old.rows.length === rows.length && old.rows.every((h, i) => h === rows[i])) return
  rowsBox.value = box
}
function measure() {
  measureRows()
  const composer = rootEl.value?.closest<HTMLElement>('[data-run-composer]')
  const column = composer?.closest<HTMLElement>('[data-run-frame]')
  if (!composer || !column) return
  const own = listEl.value?.offsetHeight ?? 0
  conversationPx.value = Math.max(0, column.clientHeight - composer.offsetHeight + own)
}
onMounted(() => {
  measure()
  const composer = rootEl.value?.closest<HTMLElement>('[data-run-composer]')
  if (!composer || typeof ResizeObserver === 'undefined') return
  observer = new ResizeObserver(measure)
  observer.observe(composer)
  const frame = composer.closest<HTMLElement>('[data-run-frame]')
  if (frame) observer.observe(frame)
})
onBeforeUnmount(() => observer?.disconnect())

function reset() {
  userHeight.value = null
  collapsed.value = false
  editingId.value = null
  stopObservingNote()
}
watch(() => props.runId, reset)
watch(() => props.sending, (now, before) => { if (before && !now) reset() })

async function removeOne(id: string) {
  if (!(await confirm({
    title: t('run.quotes.removeConfirmTitle'),
    message: t('run.quotes.removeConfirmMessage'),
    confirmLabel: t('run.quotes.remove'),
  }))) return
  emit('remove', id)
}
async function removeAll() {
  const n = props.quotes.length
  if (!(await confirm({
    title: t('run.quotes.removeAllConfirmTitle'),
    message: t('run.quotes.removeAllConfirmMessage', { n }),
    confirmLabel: t('run.quotes.removeAll'),
  }))) return
  for (const q of [...props.quotes]) emit('remove', q.id)
}

// Handle on the top edge, like the composer's: drag up to make the list taller,
// double-click to reset, arrow keys. The list is as tall as its rows until the
// first drag, so the drag starts from what is on screen.
let dragStartY = 0
let dragStartHeight = 0
function onHandleDown(e: PointerEvent) {
  dragging.value = true
  dragStartY = e.clientY
  dragStartHeight = listEl.value?.offsetHeight ?? listHeight.value
  ;(e.currentTarget as HTMLElement).setPointerCapture(e.pointerId)
}
function onHandleMove(e: PointerEvent) {
  if (!dragging.value) return
  userHeight.value = clampQuoteListHeight(dragStartHeight + dragStartY - e.clientY, ROW_PX, conversationPx.value)
}
function onHandleUp() {
  dragging.value = false
}
function onHandleKey(e: KeyboardEvent) {
  if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
  e.preventDefault()
  userHeight.value = stepQuoteListHeight(listEl.value?.offsetHeight ?? listHeight.value, e.key === 'ArrowUp' ? 'up' : 'down', ROW_PX, conversationPx.value)
}

// In-place note editor. Enter saves, Shift+Enter breaks the line (a note typed in
// the Quote popover may span lines), Esc drops the change, leaving the field saves.
const editingId = ref<string | null>(null)
const editText = ref('')
const noteInput = ref<HTMLTextAreaElement[] | HTMLTextAreaElement | null>(null)
// Rows change height when quotes or notes come and go, or a note is being edited.
watch(() => [props.quotes, editingId.value, collapsed.value], measureRows, { deep: true, flush: 'post' })
// A note dragged taller grows its row too, which the watch above cannot see.
let observedNote: HTMLTextAreaElement | null = null
function stopObservingNote() {
  if (observedNote) observer?.unobserve(observedNote)
  observedNote = null
}
function startEdit(q: DraftQuote) {
  editingId.value = q.id
  editText.value = q.note ?? ''
  void nextTick(() => {
    const el = Array.isArray(noteInput.value) ? noteInput.value[0] : noteInput.value
    el?.focus()
    stopObservingNote()
    if (el && observer) {
      observedNote = el
      observer.observe(el)
    }
  })
}
function saveEdit() {
  const id = editingId.value
  if (!id) return
  editingId.value = null
  stopObservingNote()
  const current = props.quotes.find((q) => q.id === id)
  if (!current) return
  // A quote needs a note (UX-176): clearing it asks first. A note that was
  // already blank (an old draft) left blank is no change, so nothing to ask.
  if (isBlankNote(editText.value)) {
    if (!isBlankNote(current.note)) void confirmClearNote(id)
    return
  }
  if ((current.note ?? '') !== editText.value) emit('setNote', id, editText.value)
}
// Asked after the editor has closed, so the blur the dialog causes is a no-op.
// Cancel (focused, also Esc) keeps the old note; the user already answered, so
// Remove does not ask again as the row's own Remove button does.
async function confirmClearNote(id: string) {
  if (!(await confirm({
    title: t('run.quotes.clearNoteTitle'),
    message: t('run.quotes.clearNoteMessage'),
    cancelLabel: t('run.quotes.keepNote'),
    confirmLabel: t('run.quotes.remove'),
    focusCancel: true,
  }))) return
  emit('remove', id)
}
function cancelEdit() {
  editingId.value = null
  stopObservingNote()
}
function onNoteKey(e: KeyboardEvent) {
  if (isImeKey(e)) return // the Esc that cancels IME text must not drop the edit
  if (e.key === 'Enter' && !e.shiftKey && !e.isComposing) {
    e.preventDefault()
    saveEdit()
  } else if (e.key === 'Escape') {
    e.preventDefault()
    e.stopPropagation()
    cancelEdit()
  }
}

const btn = 'flex h-7 w-7 shrink-0 cursor-pointer items-center justify-center rounded text-foreground/60 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-default disabled:opacity-40'
</script>

<template>
  <section ref="rootEl" class="relative mb-1.5 rounded-[10px] border border-border bg-muted text-xs">
    <!-- eslint-disable-next-line vuejs-accessibility/no-static-element-interactions -- a focusable separator is a widget (ARIA 1.2 window splitter); aria-query lists separator as structure only -->
    <div
      v-if="multiple && !collapsed"
      role="separator"
      aria-orientation="horizontal"
      tabindex="0"
      :aria-valuenow="listHeight"
      :aria-valuemin="ROW_PX"
      :aria-valuemax="listMax"
      :title="t('run.quotes.resize')"
      :aria-label="t('run.quotes.resize')"
      class="group absolute inset-x-0 -top-1 z-10 flex h-2 cursor-ns-resize touch-none justify-center focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
      @pointerdown="onHandleDown"
      @pointermove="onHandleMove"
      @pointerup="onHandleUp"
      @pointercancel="onHandleUp"
      @dblclick="userHeight = null"
      @keydown="onHandleKey"
    >
      <span class="mt-0.5 h-1 w-9 rounded-full" :class="dragging ? 'bg-primary' : 'bg-border group-hover:bg-foreground/40'" />
    </div>
    <header class="flex min-h-8 items-center gap-2 py-0.5 pl-1 pr-2.5">
      <component
        :is="multiple ? 'button' : 'div'"
        class="flex min-w-0 flex-1 items-center gap-1.5 rounded text-left"
        :class="multiple ? 'h-7 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring' : ''"
        v-bind="multiple ? {
          type: 'button',
          'aria-expanded': !collapsed,
          title: collapsed ? t('run.quotes.expand') : t('run.quotes.collapse'),
        } : {}"
        @click="multiple && (collapsed = !collapsed)"
      >
        <template v-if="multiple">
          <ChevronRight v-if="collapsed" class="h-3.5 w-3.5 shrink-0" />
          <ChevronDown v-else class="h-3.5 w-3.5 shrink-0" />
        </template>
        <Quote v-else class="h-3.5 w-3.5 shrink-0 opacity-60" />
        <span class="truncate font-medium text-foreground">
          {{ t('run.quotes.count', { n: quotes.length }, quotes.length) }}<template v-if="withNotes">{{ ' ' }}{{ t('run.quotes.withNotes', { n: withNotes }) }}</template>
        </span>
      </component>
      <button
        v-if="multiple"
        type="button"
        class="h-7 shrink-0 cursor-pointer rounded px-2 text-foreground/70 hover:bg-accent hover:text-foreground focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring disabled:cursor-default disabled:opacity-40"
        :title="t('run.quotes.removeAllTitle', { n: quotes.length })"
        :disabled="sending"
        @click="removeAll"
      >
        {{ t('run.quotes.removeAll') }}
      </button>
    </header>

    <template v-if="!collapsed">
      <ol
        ref="listEl"
        class="space-y-1 overflow-y-auto px-1.5 pb-1.5 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring focus-visible:ring-inset"
        :style="multiple ? { maxHeight: `${listHeight}px`, ...(userHeight == null ? {} : { height: `${listHeight}px` }) } : undefined"
        tabindex="0"
        :aria-label="t('run.quotes.listAria')"
      >
        <!-- Hover fills with accent (UR-59): a foreground/5 tint over bg-card hardly shows in the dark theme. -->
        <li
          v-for="(q, qi) in quotes"
          :key="q.id"
          class="rounded-md border border-border bg-card"
          :class="linkOf(q) ? 'transition-colors hover:bg-accent' : ''"
        >
          <div class="flex min-h-8 items-center gap-2 pl-1.5 pr-0.5">
            <span class="flex h-5 min-w-5 shrink-0 items-center justify-center rounded-[4px] bg-muted px-1 text-2xs font-semibold text-muted-foreground">{{ qi + 1 }}</span>
            <component
              :is="linkOf(q) ? 'button' : 'div'"
              class="min-w-0 flex-1 rounded py-1 text-left"
              :class="linkOf(q) ? 'cursor-pointer px-1 -mx-1 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring' : ''"
              v-bind="linkOf(q) ? { type: 'button' } : {}"
              :title="rowTitle(q)"
              @click="follow(q)"
            >
              <div class="flex items-center gap-2">
                <QuoteExcerpt :text="q.excerpt" truncate :mono="q.kind === 'file'" class="flex-1" />
                <span v-if="q.kind === 'file'" class="max-w-[40%] shrink-0 truncate font-mono text-2xs text-muted-foreground">{{ fileLabel(q) }}</span>
                <!-- Brought back from the side chat (TU-09): named, as its run is hidden; it leads to the side chat's tab,
                     or says here why not, as the disabled jump button cannot take the focus to show its tooltip. -->
                <span v-else-if="q.origin === 'side_chat'" class="flex min-w-0 max-w-[50%] shrink-0 items-center gap-1 text-2xs text-muted-foreground">
                  <span class="shrink-0">{{ t('run.sideChat.title') }}</span>
                  <template v-if="missing(q)">
                    <Unlink class="h-3.5 w-3.5 shrink-0" />
                    <span class="truncate italic">{{ reasonText(missing(q)) }}</span>
                  </template>
                </span>
                <span v-else-if="missing(q) === 'notLoaded' || missing(q) === 'gone'" class="flex shrink-0 items-center gap-1 text-2xs italic text-muted-foreground">
                  <History v-if="missing(q) === 'notLoaded'" class="h-3.5 w-3.5 shrink-0" />
                  <Unlink v-else class="h-3.5 w-3.5 shrink-0" />
                  {{ missing(q) === 'notLoaded' ? t('run.quotes.notLoadedShort') : t('streamLog.quotes.sourceGone') }}
                </span>
              </div>
              <div
                v-if="q.note?.trim()"
                class="mt-1 flex gap-1.5 border-t border-dashed border-border pt-1 text-foreground"
                :title="t('run.quotes.noteTitle', { note: q.note })"
              >
                <CornerDownRight class="mt-0.5 h-3.5 w-3.5 shrink-0 text-muted-foreground" aria-hidden="true" />
                <span class="block min-w-0 truncate text-xs">{{ q.note }}</span>
              </div>
            </component>
            <!-- Shows the row leads somewhere; not locked while sending, as it leaves the draft as it is. -->
            <template v-if="q.kind !== 'text'">
              <span v-if="!linkOf(q)" class="inline-flex" :title="reasonText(missing(q)) || jumpLabel(q)">
                <button type="button" :class="btn" disabled aria-disabled="true" :aria-label="jumpLabel(q)">
                  <LocateFixed class="h-3.5 w-3.5" />
                </button>
              </span>
              <button
                v-else
                type="button"
                :class="btn"
                :title="jumpLabel(q)"
                :aria-label="jumpLabel(q)"
                @click="follow(q)"
              >
                <LocateFixed class="h-3.5 w-3.5" />
              </button>
            </template>
            <button
              type="button"
              :class="btn"
              :title="isBlankNote(q.note) ? t('run.quotes.addNote') : t('run.quotes.editNote')"
              :aria-label="isBlankNote(q.note) ? t('run.quotes.addNote') : t('run.quotes.editNote')"
              :disabled="sending"
              @click="startEdit(q)"
            >
              <Pencil class="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              :class="btn"
              :title="t('run.quotes.remove')"
              :aria-label="t('run.quotes.remove')"
              :disabled="sending"
              @click="removeOne(q.id)"
            >
              <X class="h-3.5 w-3.5" />
            </button>
          </div>
          <!-- Two lines to start, dragged taller up to max-h-32 so the composer stays on screen;
               the key hint stays level with the first line. -->
          <div v-if="editingId === q.id" class="flex items-start gap-2 pb-1.5 pl-6">
            <textarea
              ref="noteInput"
              v-model="editText"
              rows="2"
              class="max-h-32 min-w-0 flex-1 resize-y rounded border border-border bg-background px-2 py-1 text-2xs text-foreground placeholder:text-muted-foreground/70 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
              :placeholder="t('run.quotes.notePlaceholder')"
              :aria-label="t('run.quotes.notePlaceholder')"
              @keydown="onNoteKey"
              @blur="saveEdit"
            />
            <span class="shrink-0 pt-[5px] text-2xs text-muted-foreground">{{ t('run.quotes.noteKeys') }}</span>
          </div>
        </li>
      </ol>
    </template>
  </section>
</template>
