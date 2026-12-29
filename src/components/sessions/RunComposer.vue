<script setup lang="ts">
// The composer under the AI result: palettes, attachments, prompt input and
// the run controls. RunView shows it once a run is open; the usage row that
// sat above the input is now RunStatusBar. State lives in useRunSession.
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useElementSize, useWindowSize } from '@vueuse/core'
import {
  Play, Square, FileText, Send, FolderClosed, X,
  Paperclip, Clock, Pencil, MessageSquareText, MessagesSquare, BookOpen, Server, Globe, Puzzle, GitPullRequest, AlertTriangle,
  AlarmClock, AlarmClockOff,
} from 'lucide-vue-next'
import CapturePicker from '@/components/CapturePicker.vue'
import TodoChecklistPicker from '@/components/TodoChecklistPicker.vue'
import RunAttentionBanner from '@/components/RunAttentionBanner.vue'
import { Button, InfoTip } from '@/components/ui'
import { COMPOSER_KEY_STEP_PX, COMPOSER_MIN_PX, composerMaxHeight, stepDragHeight } from '@/lib/autoGrow'
import { COMPACT_CHIPS_BELOW, hideOptionalChips } from '@/lib/composerChipLayout'
import { composerListAria, listboxOptionId, pointerTracker, type PointerPoint } from '@/lib/composerListbox'
import { quoteSourceLoadable } from '@/lib/liveQuoteJump'
import { draftQuoteLink, type DraftQuoteLink } from '@/lib/quote'
import ComposerQuoteBlock from './ComposerQuoteBlock.vue'
import ComposerMentionOverlay from './ComposerMentionOverlay.vue'
import ComposerRefList from './ComposerRefList.vue'
import ComposerSideChatChips from './ComposerSideChatChips.vue'
import { COMPOSER_TEXT } from './composerTextStyle'
import ComposerModelPicker from './modelPicker/ComposerModelPicker.vue'
import RunComposerChips from './RunComposerChips.vue'
import RunComposerMcp from './RunComposerMcp.vue'
import LimitResumeChip from './LimitResumeChip.vue'
import CacheExpiryChip from './CacheExpiryChip.vue'
import { useRunSession } from './useRunSession'
import { useSideChatIfProvided } from './useSideChat'
import { useComposerModelPicker } from './useComposerModelPicker'
import { useMessageQueueStore } from '@/stores/messageQueue'
import RunMcpBlockedNotice from './RunMcpBlockedNotice.vue'
import RunSignInNotice from './RunSignInNotice.vue'
import { enterUnlessIme, escUnlessIme } from '@/lib/imeKey'
import { IS_MAC } from '@/lib/appMenu'
import { formatAccelerator } from '@/lib/keymap'
import { isMirroredRun } from '@/lib/mirroredSession'
import { SIDE_CHAT_SLASH, puppeteerOwnedSlash } from '@/lib/slashCommand'

const { t } = useI18n()
const {
  features, projectId, session, currentStatus, currentRun, followUpInput,
  sendingFollowUp, pendingImages, pendingFiles, isDraggingFile,
  removePendingFile, onPickFiles, onComposerPaste, removePendingImage, chatEligible,
  chatPlaceholder, chatSendLabel, primaryQueues, primaryDisabled, handlePrimaryAction,
  startComposerDrag, resetComposerHeight, composerEl, mentionOpen, mentionIndex, slashOpen,
  commitComposerHeight,
  slashIndex, slashItems, slashRows, selectSlash, onComposerInput, mentionItems, selectMention, mentionChipResolve, ensureProjectFiles,
  insertCaptureRef, composerChecklist, applyChecklist, linkPicked,
  onComposerKeydown, sendAndNext, handleSendFollowUp, handleCancel, stopping, turnBusy, queuedMessages, composerSteerHeld, queueNotice, handleQueue,
  sendQueuedNow, removeQueuedMessage, chipsEditable, editingQueuedId, queuedEditText, startQueuedEdit, saveQueuedEdit,
  cancelQueuedEdit, currentRunId, draftQuotes, removeDraftQuote, setDraftQuoteNote,
  shownHasMessage, isViewingHistory, historyHasMore, historyHasMoreBelow, liveHasMore, liveLoadingMore, jumpToQuote, openFile,
  editingMessage, rewindingEdit, cancelEditResend, mentionRefs,
} = useRunSession()
const { modelPicker, pickerProps, onSelectModel, onSelectEffort, onSelectAccount, onSelectMode, onPickerClosed } = useComposerModelPicker()
// Quotes brought back from the side chat lead there (none without RunView around).
const sideChat = useSideChatIfProvided()

// A scheduled chip's Unschedule (SE-15): back to a plain budget hold.
const queueStore = useMessageQueueStore()
function unwatchQueued(itemId: string) {
  if (currentRunId.value) queueStore.unwatch(currentRunId.value, itemId)
}
// A read-only chip pencil's description: set only while read-only, so an editable pencil is not described.
const editOtherWindowId = useId()

// `#` PR mentions: the popup's state, the chips, and the rows the draft's references get; side chat chips (SE-46).
const {
  popup: mentionPopup, isPrRef, isForeignPr, refRows, sideChatChips, openPrInbox, sessionDropZone, sessionDropActive,
} = mentionRefs
const draftRefRows = computed(() => refRows(followUpInput.value))
// The `@` popup's "Sessions" header goes above its first session row.
const firstSessionRow = computed(() => mentionItems.value.findIndex((item) => item.kind === 'session'))

// Cmd/Ctrl+Enter sends, then opens the next unread session (off in a pop-out).
const sendNextKeys = formatAccelerator('CmdOrCtrl+Enter', IS_MAC)
// Its keys sit in the hover text of the buttons it acts like (send, queue), not beside them, to keep the toolbar quiet.
const withSendNext = (title: string) => (sendAndNext.value ? `${title}\n${t('run.sendNext.hint', { keys: sendNextKeys })}` : title)
const primaryTitle = computed(() => {
  // No turn runs while it queues for background agents (BG-05): say what it waits for.
  const base = primaryQueues.value
    ? t(turnBusy.value ? 'run.queueTitle' : 'run.queueAgentsTitle')
    : currentStatus.value === 'fetched'
      ? t('run.startRunEnter')
      : currentStatus.value === 'running'
        ? t('run.sendNowTitle')
        : chatEligible.value ? t('run.resumeAndSend') : t('run.rerunWithDefault')
  return withSendNext(base)
})

// The palette shows about nine of up to ~100 rows: keep the keyboard row in
// view, also when ↑ wraps from the first row to the last.
const slashListEl = ref<HTMLElement | null>(null)
watch(slashIndex, async (i) => {
  await nextTick()
  slashListEl.value?.querySelector<HTMLElement>(`[data-slash-row="${i}"]`)?.scrollIntoView({ block: 'nearest' })
})
// The `@` / `#` list holds up to 50 files plus skills, MCP servers, sessions
// and PRs in the same box: keep its keyboard row in view too.
const mentionListEl = ref<HTMLElement | null>(null)
watch(mentionIndex, async (i) => {
  await nextTick()
  mentionListEl.value?.querySelector<HTMLElement>(`[data-mention-row="${i}"]`)?.scrollIntoView({ block: 'nearest' })
})

// Focus stays in the textarea, so it points screen readers at the open list's highlighted row.
const slashListId = useId()
const mentionListId = useId()
const listAria = computed(() => composerListAria(
  { id: slashListId, open: slashOpen.value, count: slashItems.value.length, index: slashIndex.value },
  { id: mentionListId, open: mentionPopup.value === 'rows', count: mentionItems.value.length, index: mentionIndex.value },
))
// A list scrolling under a still pointer gets a mousemove too (the engines' fake
// move, at the last pointer position): only a real move takes the highlight
// from the keyboard row. Every move is recorded, also where the pointer rests
// off the rows (header, padding, outside). The window listener is bubble phase,
// so a row's handler (target phase) compares before the window records the move.
const pointer = pointerTracker()
const pointerAt = (e: MouseEvent): PointerPoint => ({ x: e.clientX, y: e.clientY })
function pointerMovedOn(e: MouseEvent): boolean {
  return pointer.moved(pointerAt(e))
}
function recordPointer(e: MouseEvent) {
  pointer.record(pointerAt(e))
}
onMounted(() => window.addEventListener('mousemove', recordPointer, { passive: true }))
onBeforeUnmount(() => window.removeEventListener('mousemove', recordPointer))
function hoverSlash(e: MouseEvent, i: number) {
  if (pointerMovedOn(e)) slashIndex.value = i
}
function hoverMention(e: MouseEvent, i: number) {
  if (pointerMovedOn(e)) mentionIndex.value = i
}

// The model picker and the Response style chip drop their labels when the
// Session pane is narrow (V3-34) or the full toolbar row does not fit
// (lib/composerChipLayout).
// The composer spans the pane, so its own width is the pane's, whatever the
// sidebar or a split view takes. Before the first measurement assume the floor
// is met, so the first layout is the full one and gets measured.
const composerRoot = ref<HTMLElement | null>(null)
const paneWidth = ref(COMPACT_CHIPS_BELOW)
let paneObserver: ResizeObserver | null = null
let measureFrame = 0
const toolbarRow = ref<HTMLElement | null>(null)
const toolbarStart = ref<HTMLElement | null>(null)
const toolbarEnd = ref<HTMLElement | null>(null)
const rowWidth = ref(0)
const rowGap = ref(0)
const endNow = ref(0)
// The start group's full width. Read directly while it is laid out full; while
// folded it is the folded width plus what folding saved (sampled on the first
// folded layout after a full one), so a chip that comes or goes while folded
// (cache expiry hides when a turn starts) still moves the estimate.
const startFull = ref(0)
let foldSaving: number | null = null
function measureToolbar() {
  const row = toolbarRow.value
  const start = toolbarStart.value
  const end = toolbarEnd.value
  if (!row || !start || !end) return
  const style = getComputedStyle(row)
  rowWidth.value = row.clientWidth - (parseFloat(style.paddingLeft) || 0) - (parseFloat(style.paddingRight) || 0)
  rowGap.value = parseFloat(style.columnGap) || 0
  endNow.value = end.getBoundingClientRect().width
  const startNow = start.getBoundingClientRect().width
  // The DOM attribute, not the computed: it says which layout was really drawn.
  if (start.dataset.compact === undefined) {
    startFull.value = startNow
    foldSaving = null
    return
  }
  // A folded group squeezed by the row (it is min-w-0, the end group does not
  // shrink) is narrower than its content and fills the row exactly: that width
  // says nothing about the chips, keep the estimate. An exact fit is skipped
  // too, which only keeps the estimate. The 0.5 absorbs sub-pixel widths.
  if (!startFull.value || startNow + rowGap.value + endNow.value >= rowWidth.value - 0.5) return
  if (foldSaving === null) foldSaving = startFull.value - startNow
  startFull.value = startNow + foldSaving
}
// Another session has other chips: measure again.
watch(currentRunId, () => { startFull.value = 0; foldSaving = null })
onMounted(() => {
  const el = composerRoot.value
  if (!el || typeof ResizeObserver === 'undefined') return
  paneWidth.value = el.clientWidth
  // A chip label loading, a run action shown or hidden, or the pane resizing
  // resizes one of these, and the row is measured again. On the next frame, not
  // inside the callback: a fold flip resizes the start group, and doing that in
  // the callback logs "ResizeObserver loop completed with undelivered
  // notifications" (see StreamLog).
  paneObserver = new ResizeObserver(() => {
    if (measureFrame) return
    measureFrame = requestAnimationFrame(() => {
      measureFrame = 0
      paneWidth.value = el.clientWidth
      measureToolbar()
    })
  })
  for (const target of [el, toolbarStart.value, toolbarEnd.value]) if (target) paneObserver.observe(target)
})
onBeforeUnmount(() => {
  paneObserver?.disconnect()
  cancelAnimationFrame(measureFrame)
})
const compactChips = computed(() => hideOptionalChips({
  paneWidth: paneWidth.value,
  rowWidth: rowWidth.value,
  startFull: startFull.value,
  endNow: endNow.value,
  gap: rowGap.value,
}))
// Claude lists model and effort: their row says a pick opens the model picker (useRunSettingsSlash).
// `btw` asks in the Side chat (useSideChatSlash), on both engines.
const paletteRows = computed(() => slashRows.value.map((row) => {
  if (puppeteerOwnedSlash(`/${row.name}`)) return { ...row, tip: t('run.slashRunSettingsTip') }
  return row.name === SIDE_CHAT_SLASH ? { ...row, tip: t('run.sideChat.slashTip') } : row
}))

// A pasted or restored `@path` needs the project file list to show as a chip;
// the call returns at once when the list is already loaded.
watch(() => followUpInput.value.includes('@'), (hasAt) => {
  if (hasAt) void ensureProjectFiles()
})

// Where each quote card above the composer leads (UR-29), from what the log
// shows now: a history window or the live copy may leave the quoted message unloaded.
const quoteLinks = computed(() => {
  const moreLoadable = quoteSourceLoadable({ isViewingHistory, historyHasMore, historyHasMoreBelow, liveHasMore, liveLoadingMore })
  const sideChats = sideChat?.quoteSideChats.value
  return new Map(draftQuotes.value.map((q) => [q.id, draftQuoteLink(q, shownHasMessage, moreLoadable, sideChats)]))
})
function followQuote(link: DraftQuoteLink) {
  if (link.to === 'file') openFile(link.path, link.line)
  else if (link.to === 'message') void jumpToQuote(link.quote)
  else if (link.to === 'sideChat') void sideChat?.jumpToSideChatQuote(link.sideRunId, link.quote)
}

// The resize grip from the keyboard: the arrows step the floor a drag sets,
// Home forgets it as a double click does. Its value and cap are live state, so
// they stay right after a drag, auto-grow or a window resize. The value reads 0
// until the first measurement, hence the minimum; a floor kept from a taller
// window can pass the cap, so the announced max includes the value.
const { height: composerPx } = useElementSize(composerEl, undefined, { box: 'border-box' })
const { height: windowPx } = useWindowSize()
const gripMax = computed(() => Math.max(COMPOSER_MIN_PX, composerMaxHeight(windowPx.value)))
const gripNow = computed(() => Math.max(COMPOSER_MIN_PX, Math.round(composerPx.value)))
function onGripKey(e: KeyboardEvent) {
  if (e.altKey || e.ctrlKey || e.metaKey) return
  if (e.key === 'Home') {
    e.preventDefault()
    resetComposerHeight()
    return
  }
  const el = composerEl.value
  if (!el) return
  const next = stepDragHeight(el.offsetHeight, e.key, COMPOSER_KEY_STEP_PX, COMPOSER_MIN_PX, gripMax.value)
  if (next == null) return
  e.preventDefault()
  commitComposerHeight(next)
}

// The queued-message editor takes focus as it opens.
const vFocus = { mounted: (el: HTMLTextAreaElement) => el.focus() }
</script>

<template>
  <div ref="composerRoot" data-run-composer class="border-t border-border bg-card/40 px-3 py-2 shrink-0">
    <RunAttentionBanner
      v-if="currentStatus === 'running' && session?.attention.length"
      :notices="session.attention"
      @stop="handleCancel"
    />
    <RunMcpBlockedNotice :run-id="currentRunId" :project-id="projectId" />
    <RunSignInNotice />
    <div class="relative">
      <!-- Slash-command palette (anchored above the textarea) -->
      <div
        v-if="slashOpen && slashItems.length"
        ref="slashListEl"
        class="absolute bottom-full left-0 mb-1 max-h-60 w-72 max-w-full overflow-y-auto rounded-md border border-popover-border bg-popover shadow-lg z-20"
      >
        <ul :id="slashListId" role="listbox" :aria-label="t('run.slashListLabel')" class="py-1 text-xs">
          <li
            v-for="(row, i) in paletteRows"
            :id="listboxOptionId(slashListId, i)"
            :key="`${i}:${row.name}`"
            role="option"
            tabindex="-1"
            :aria-selected="i === slashIndex"
            :data-slash-row="i"
            class="flex items-center gap-2 px-3 py-1.5 cursor-pointer font-mono"
            :class="i === slashIndex ? 'bg-primary/15 text-foreground' : 'text-foreground/80 hover:bg-muted'"
            @mousedown.prevent.left.exact="selectSlash(row.name)"
            @mousemove="hoverSlash($event, i)"
          >
            <span class="text-primary">/</span>
            <!-- InfoTip has several root nodes and an inline-flex shrink-0 trigger, so the name truncates by its own cap -->
            <InfoTip v-if="row.tip" :text="row.tip">
              <template #trigger><span class="block max-w-56 truncate">{{ row.name }}</span></template>
            </InfoTip>
            <span v-else class="truncate">{{ row.name }}</span>
            <span v-if="row.badge" class="ml-auto inline-flex shrink-0 text-muted-foreground">
              <InfoTip :text="t(row.badge === 'global' ? 'run.slashScopeGlobal' : row.badge === 'prompt' ? 'run.slashScopePrompt' : 'run.slashScopePlugin')">
                <template #trigger>
                  <Globe v-if="row.badge === 'global'" class="h-3 w-3" />
                  <FileText v-else-if="row.badge === 'prompt'" class="h-3 w-3" />
                  <Puzzle v-else class="h-3 w-3" />
                </template>
              </InfoTip>
            </span>
          </li>
        </ul>
      </div>

      <!-- @-mention / #PR autocomplete popup (anchored above the textarea) -->
      <div
        v-if="mentionPopup"
        ref="mentionListEl"
        class="absolute bottom-full left-0 mb-1 max-h-60 w-[28rem] max-w-full overflow-y-auto rounded-md border border-popover-border bg-popover shadow-lg z-20"
      >
        <!-- `#` with nothing to list: the PR Inbox is off, or its lists are empty -->
        <div v-if="mentionPopup !== 'rows'" class="flex items-center gap-2 px-3 py-2 text-xs text-muted-foreground">
          <span>{{ t(mentionPopup === 'off' ? 'run.prMention.off' : 'run.prMention.empty') }}</span>
          <button
            v-if="mentionPopup === 'empty'"
            type="button"
            class="ml-auto shrink-0 text-primary hover:underline cursor-pointer"
            @mousedown.prevent.left.exact="openPrInbox"
          >
            {{ t('run.prMention.openInbox') }}
          </button>
        </div>
        <ul v-else :id="mentionListId" role="listbox" :aria-label="t('run.mentionListLabel')" class="py-1 text-xs">
          <!-- Skills / MCP servers come first; a mention is only text for the agent -->
          <li
            v-if="mentionItems[0].kind === 'skill' || mentionItems[0].kind === 'mcp'"
            role="presentation"
            class="px-3 pb-1 pt-0.5 font-sans text-2xs text-muted-foreground"
            @mousedown.prevent
          >
            {{ t('run.mentionSourceHint') }}
          </li>
          <template
            v-for="(item, i) in mentionItems"
            :key="item.kind === 'file' ? 'file:' + item.path : item.kind === 'pr' ? 'pr:' + item.pr.html_url
              : item.kind === 'session' ? 'session:' + item.session.id : item.kind + ':' + item.name"
          >
          <li
            v-if="i === firstSessionRow"
            role="presentation"
            class="px-3 pb-1 pt-1.5 font-sans text-2xs text-muted-foreground"
            @mousedown.prevent
          >
            {{ t('run.sessionMention.group') }}
          </li>
          <li
            :id="listboxOptionId(mentionListId, i)"
            role="option"
            tabindex="-1"
            :aria-selected="i === mentionIndex"
            :data-mention-row="i"
            class="flex items-center gap-2 px-3 py-1.5 cursor-pointer font-mono"
            :class="i === mentionIndex ? 'bg-primary/15 text-foreground' : 'text-foreground/80 hover:bg-muted'"
            @mousedown.prevent.left.exact="selectMention(item)"
            @mousemove="hoverMention($event, i)"
          >
            <template v-if="item.kind === 'file'">
              <component :is="item.is_dir ? FolderClosed : FileText" class="h-3.5 w-3.5 shrink-0 opacity-60" />
              <span class="truncate">{{ item.path }}{{ item.is_dir ? '/' : '' }}</span>
            </template>
            <template v-else-if="item.kind === 'pr'">
              <GitPullRequest class="h-3.5 w-3.5 shrink-0 opacity-60" />
              <span class="shrink-0">#{{ item.pr.number }}</span>
              <span class="shrink-0 text-muted-foreground">{{ item.pr.owner }}/{{ item.pr.repo }}</span>
              <span class="truncate font-sans">{{ item.pr.title }}</span>
              <AlertTriangle
                v-if="isForeignPr(item.pr)"
                class="ml-auto h-3 w-3 shrink-0 text-warning"
                :title="t('run.prMention.foreignAccount', { account: item.pr.account_label })"
                :aria-label="t('run.prMention.foreignAccount', { account: item.pr.account_label })"
              />
            </template>
            <template v-else-if="item.kind === 'session'">
              <component :is="item.session.sideOf ? MessagesSquare : MessageSquareText" class="h-3.5 w-3.5 shrink-0 opacity-60" />
              <span class="truncate font-sans">
                {{ item.session.title || t(item.session.sideOf ? 'run.sideChat.untitled' : 'palette.untitledSession') }}
              </span>
              <span class="ml-auto shrink-0 text-muted-foreground">{{ item.session.short }}</span>
              <span v-if="item.session.sideOf" class="shrink-0 font-sans text-2xs text-muted-foreground">
                {{ t('run.sideChat.title') }}
              </span>
              <span v-else-if="item.session.archived" class="shrink-0 font-sans text-2xs text-muted-foreground">
                {{ t('run.sessionMention.archived') }}
              </span>
            </template>
            <template v-else>
              <component :is="item.kind === 'skill' ? BookOpen : Server" class="h-3.5 w-3.5 shrink-0 opacity-60" />
              <span class="truncate">{{ item.name }}</span>
              <span class="ml-auto shrink-0 font-sans text-2xs text-muted-foreground">
                {{ item.kind === 'skill' ? t('run.mentionKindSkill') : t('run.mentionKindMcp') }}
              </span>
            </template>
          </li>
          </template>
        </ul>
      </div>

      <!-- Messages queued while a turn runs (UX-25): sent one per turn end -->
      <div v-if="queuedMessages.length" class="mb-2 space-y-1.5">
        <p v-if="queueNotice" class="text-2xs text-muted-foreground">{{ queueNotice }}</p>
        <div class="flex flex-wrap gap-1.5">
          <div
            v-for="msg in queuedMessages"
            :key="msg.id"
            class="group flex items-center gap-1.5 rounded-md border border-primary/40 bg-primary/10 text-xs text-primary"
            :class="editingQueuedId === msg.id ? 'w-full items-start p-1.5' : 'h-7 max-w-72 pl-2 pr-1'"
            :title="editingQueuedId === msg.id ? undefined : msg.text"
          >
            <Clock class="h-3.5 w-3.5 shrink-0 opacity-70" />
            <textarea
              v-if="editingQueuedId === msg.id"
              v-focus
              v-model="queuedEditText"
              rows="3"
              class="min-w-0 flex-1 resize-y bg-transparent font-mono text-xs text-foreground focus:outline-none"
              :aria-label="t('run.queuedEdit')"
              @keydown.enter.exact="enterUnlessIme($event, saveQueuedEdit)"
              @keydown.esc.stop="escUnlessIme($event, cancelQueuedEdit)"
              @blur="saveQueuedEdit"
            />
            <template v-else>
              <span class="truncate">{{ msg.label || t('run.queuedAttachmentsOnly') }}</span>
              <span v-if="msg.picksLabel" class="max-w-28 shrink-0 truncate text-2xs">{{ msg.picksLabel }}</span>
              <span v-if="msg.watchLabel" class="flex shrink-0 items-center gap-0.5 text-2xs">
                <AlarmClock class="h-3 w-3" />{{ msg.watchLabel }}
              </span>
              <span v-if="msg.attachments" class="flex shrink-0 items-center gap-0.5">
                <Paperclip class="h-3 w-3" />{{ msg.attachments }}
              </span>
              <!-- Only the window that sends the Queue edits a chip; elsewhere the tip says where (also on keyboard focus). -->
              <InfoTip :text="chipsEditable ? t('run.queuedEdit') : t('run.queuedEditOtherWindow')">
                <template #trigger>
                  <button
                    class="h-5 w-5 shrink-0 rounded flex items-center justify-center"
                    :class="chipsEditable ? 'cursor-pointer hover:bg-foreground/10' : 'opacity-40 cursor-default'"
                    :aria-disabled="!chipsEditable || undefined"
                    :aria-label="t('run.queuedEdit')"
                    :aria-describedby="chipsEditable ? undefined : editOtherWindowId"
                    @click="startQueuedEdit(msg.id)"
                  >
                    <Pencil class="h-3 w-3" />
                  </button>
                </template>
              </InfoTip>
              <!-- An InfoTip, not a title: a held Send now must say why on keyboard focus too. -->
              <InfoTip :text="msg.sendNowHeld ? t('run.queuedSendNowHeld') : t('run.queuedSendNow')">
                <template #trigger>
                  <button
                    class="h-5 w-5 shrink-0 rounded flex items-center justify-center disabled:opacity-40 disabled:cursor-default"
                    :class="[
                      msg.sendNowHeld ? 'opacity-40 cursor-default' : 'cursor-pointer hover:bg-foreground/10',
                      msg.sendNowStrong && 'bg-primary text-primary-foreground',
                    ]"
                    :disabled="sendingFollowUp"
                    :aria-disabled="msg.sendNowHeld || undefined"
                    :aria-label="msg.sendNowHeld ? t('run.queuedSendNowHeld') : t('run.queuedSendNow')"
                    @click="sendQueuedNow(msg.id)"
                  >
                    <Send class="h-3 w-3" />
                  </button>
                </template>
              </InfoTip>
              <button
                v-if="msg.watched"
                class="h-5 w-5 shrink-0 rounded flex items-center justify-center hover:bg-foreground/10 cursor-pointer"
                :title="t('queueWatch.unwatch')"
                :aria-label="t('queueWatch.unwatch')"
                @click="unwatchQueued(msg.id)"
              >
                <AlarmClockOff class="h-3 w-3" />
              </button>
              <button
                class="h-5 w-5 shrink-0 rounded flex items-center justify-center hover:bg-foreground/10 cursor-pointer"
                :title="t('run.queuedRemove')"
                :aria-label="t('run.queuedRemove')"
                @click="removeQueuedMessage(msg.id)"
              >
                <X class="h-3 w-3" />
              </button>
            </template>
          </div>
        </div>
        <!-- Last, so the chips' spacing stays as it was; one description for every read-only pencil, hidden as loose text. -->
        <span v-if="!chipsEditable" :id="editOtherWindowId" class="sr-only" aria-hidden="true">{{ t('run.queuedEditOtherWindow') }}</span>
      </div>

      <!-- Editing a sent message (UX-30): Send rewinds to just before it, Cancel brings the old draft back -->
      <div
        v-if="editingMessage"
        class="mb-2 flex items-center gap-2 rounded-md border border-warning/40 bg-warning/10 px-2 py-1 text-xs text-warning"
        role="status"
      >
        <Pencil class="h-3.5 w-3.5 shrink-0" />
        <span class="min-w-0 flex-1">
          {{
            editingMessage.rewound
              ? t('run.editResend.bannerRewound')
              : editingMessage.number
                ? t('run.editResend.banner', { n: editingMessage.number })
                : t('run.editResend.bannerNoNumber')
          }}
        </span>
        <Button
          variant="ghost"
          size="xs"
          class="shrink-0"
          :disabled="sendingFollowUp || rewindingEdit"
          @click="cancelEditResend"
        >
          {{ t('common.cancel') }}
        </Button>
      </div>

      <!-- Quote cards (UX-29): sent ahead of the message as blockquotes, each with an optional note -->
      <ComposerQuoteBlock
        v-if="draftQuotes.length"
        :quotes="draftQuotes"
        :links="quoteLinks"
        :run-id="currentRunId"
        :sending="sendingFollowUp"
        @remove="removeDraftQuote"
        @set-note="setDraftQuoteNote"
        @follow="followQuote"
      />

      <!-- Pasted/attached image thumbnails -->
      <div v-if="pendingImages.length" class="flex flex-wrap gap-2 mb-2">
        <div
          v-for="img in pendingImages"
          :key="img.id"
          class="relative h-16 w-16 rounded-md border border-border overflow-hidden group"
        >
          <img :src="img.url" class="h-full w-full object-cover" :alt="t('run.attachedImage')" />
          <button
            class="absolute top-0.5 right-0.5 h-6 w-6 rounded-full bg-background/80 border border-border flex items-center justify-center text-foreground/70 hover:text-foreground hover:bg-background cursor-pointer opacity-0 group-hover:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring transition-opacity"
            :title="t('run.removeImage')"
            :aria-label="t('run.removeImage')"
            @click="removePendingImage(img.id)"
          >
            <X class="h-3 w-3" />
          </button>
        </div>
      </div>

      <!-- Attached files referenced by path (drag-dropped non-images) and side chat chips (SE-46) -->
      <div v-if="pendingFiles.length || sideChatChips.length" class="flex flex-wrap gap-1.5 mb-2">
        <div
          v-for="file in pendingFiles"
          :key="file.id"
          class="group flex items-center gap-1 h-6 pl-2 pr-0.5 rounded-sm border border-border bg-muted text-xs max-w-64"
          :title="file.path"
        >
          <FileText class="h-3.5 w-3.5 shrink-0 opacity-60" />
          <span class="truncate font-mono">{{ file.name }}</span>
          <button
            class="h-5 w-5 rounded-sm flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-foreground/10 cursor-pointer shrink-0"
            :title="t('run.removeFile')"
            @click="removePendingFile(file.id)"
          >
            <X class="h-2.5 w-2.5" />
          </button>
        </div>
        <ComposerSideChatChips :chips="sideChatChips" />
      </div>

      <!-- A synced session is the CLI's: Send forks it first (useMirroredSend) -->
      <p v-if="isMirroredRun(currentRun)" class="mb-1 px-1 text-xs text-muted-foreground">{{ t('mirroredSession.hint') }}</p>

      <!-- Prompt input card: textarea on top, controls toolbar below -->
      <div
        ref="sessionDropZone"
        class="relative rounded-lg border border-input bg-card focus-within:ring-1 focus-within:ring-ring transition-colors"
        :data-session-drop="sendingFollowUp ? undefined : ''"
      >
        <!-- Top-edge handle (UX-65): drag up to make the composer taller, double-click
             to let it follow its text again; from the keyboard, Arrow Up / Down and Home. -->
        <!-- eslint-disable-next-line vuejs-accessibility/no-static-element-interactions -- a focusable separator is a widget (ARIA 1.2 window splitter); aria-query lists separator as structure only -->
        <div
          role="separator"
          aria-orientation="horizontal"
          tabindex="0"
          class="group/grip absolute inset-x-0 -top-1 z-10 flex h-2 cursor-ns-resize touch-none justify-center focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
          :title="t('run.resizeComposer')"
          :aria-label="t('run.resizeComposerLabel')"
          :aria-valuenow="gripNow"
          :aria-valuemin="COMPOSER_MIN_PX"
          :aria-valuemax="Math.max(gripMax, gripNow)"
          @pointerdown="startComposerDrag"
          @dblclick="resetComposerHeight"
          @keydown="onGripKey"
        >
          <span class="mt-0.5 h-1 w-9 rounded-xs bg-border transition-colors group-hover/grip:bg-muted-foreground" />
        </div>
        <!-- Drag-and-drop hint: shown while an OS file is dragged over the window -->
        <div
          v-if="isDraggingFile"
          class="absolute inset-0 z-10 flex items-center justify-center gap-2 rounded-lg border-2 border-dashed border-primary bg-primary/10 text-xs font-medium text-primary pointer-events-none"
        >
          <Paperclip class="h-4 w-4" />
          {{ t('run.dropFileToAttach') }}
        </div>
        <!-- History sessions dragged over the composer (useComposerSessionDrop) -->
        <div
          v-else-if="sessionDropActive"
          class="absolute inset-0 z-10 flex items-center justify-center gap-2 rounded-lg border-2 border-dashed border-primary bg-primary/10 text-xs font-medium text-primary pointer-events-none"
        >
          <MessageSquareText class="h-4 w-4" />
          {{ t('run.sessionDrop.hint') }}
        </div>
        <!-- `@path` chips are drawn by a layer under the textarea (VF-13) -->
        <div class="chat-text relative">
          <ComposerMentionOverlay :text="followUpInput" :textarea="composerEl" :resolve="mentionChipResolve" :is-pr-ref="isPrRef" />
          <textarea
            ref="composerEl"
            v-model="followUpInput"
            rows="1"
            :placeholder="chatPlaceholder"
            :aria-label="chatPlaceholder"
            :aria-controls="listAria.controls"
            :aria-activedescendant="listAria.activeDescendant"
            :class="[COMPOSER_TEXT, 'relative z-[1] w-full resize-none bg-transparent focus:outline-none min-h-[52px]']"
            :disabled="sendingFollowUp"
            @keydown="onComposerKeydown"
            @input="onComposerInput"
            @click="onComposerInput"
            @compositionend="onComposerInput"
            @paste="onComposerPaste"
            @blur="mentionOpen = false; slashOpen = false"
          />
        </div>
        <ComposerRefList :rows="draftRefRows" />

        <!-- Footer toolbar: attachments, the model picker, style and MCP, then the actions -->
        <div ref="toolbarRow" class="flex items-center gap-1.5 border-t border-border px-2 py-1.5">
          <div
            ref="toolbarStart"
            class="flex items-center gap-1.5"
            :class="compactChips ? 'min-w-0' : 'shrink-0'"
            :data-compact="compactChips || undefined"
          >
            <Button
              variant="ghost"
              size="icon"
              class="shrink-0"
              :disabled="sendingFollowUp"
              :title="t('run.attachFile')"
              :aria-label="t('run.attachFile')"
              @click="onPickFiles"
            >
              <Paperclip class="h-3.5 w-3.5" />
            </Button>
            <CapturePicker
              :project-id="projectId"
              :disabled="sendingFollowUp"
              @insert="insertCaptureRef"
              @picked="linkPicked"
            />
            <TodoChecklistPicker
              v-if="composerChecklist"
              :todos="composerChecklist"
              :disabled="sendingFollowUp"
              @apply="applyChecklist"
            />
            <ComposerModelPicker
              ref="modelPicker"
              v-bind="pickerProps"
              :compact="compactChips"
              @select-model="onSelectModel"
              @select-effort="onSelectEffort"
              @select-account="onSelectAccount"
              @select-mode="onSelectMode"
              @closed="onPickerClosed"
            />
            <RunComposerChips :compact="compactChips" />
            <RunComposerMcp v-if="currentRunId" :run-id="currentRunId" :running="currentStatus === 'running'" />
            <LimitResumeChip v-if="currentRunId" :run-id="currentRunId" />
            <CacheExpiryChip />
          </div>

          <div ref="toolbarEnd" class="ml-auto flex items-center gap-1.5 shrink-0">
            <Button
              v-if="currentStatus === 'running'"
              variant="outline"
              class="shrink-0"
              :title="stopping ? t('run.stopNowTitle') : t('run.cancelRunningTurn')"
              @click="handleCancel"
            >
              <Square class="h-4 w-4" fill="currentColor" />
              {{ stopping ? t('run.stopping') : t('run.cancel') }}
            </Button>
            <!-- While running, Cancel is the only action unless there is a
                 follow-up typed. Then the split action: Steer puts it into the
                 turn now (both engines take input mid-turn, D4-06 spike), Queue
                 (Enter) sends it once the turn ends. -->
            <div v-if="turnBusy && !primaryDisabled && !editingMessage" class="inline-flex shrink-0 gap-1.5">
              <!-- RT-12: an InfoTip opens at once on hover (a title shows late). -->
              <InfoTip v-if="features.isOn('sessions.steer')" :text="composerSteerHeld ? t('run.steerHeldTitle') : t('run.steerTitle')">
                <template #trigger="{ describedby }">
                  <Button
                    variant="outline"
                    :aria-disabled="composerSteerHeld || undefined"
                    :aria-describedby="describedby"
                    :class="composerSteerHeld ? 'opacity-50 cursor-default hover:bg-card active:scale-100' : undefined"
                    @click="composerSteerHeld || handleSendFollowUp(true)"
                  >
                    {{ t('run.steer') }}
                  </Button>
                </template>
              </InfoTip>
              <Button
                :title="withSendNext(t('run.queueTitle'))"
                @click="handleQueue"
              >
                {{ t('run.queue') }}
              </Button>
            </div>
            <Button
              v-if="!turnBusy"
              class="shrink-0"
              :disabled="primaryDisabled"
              @click="handlePrimaryAction"
              :title="primaryTitle"
            >
              <component v-if="!primaryQueues" :is="chatSendLabel === t('run.sendLabelRun') ? Play : Send" class="h-3.5 w-3.5" />
              {{ chatSendLabel }}
            </Button>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
