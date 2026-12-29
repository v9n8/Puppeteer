<script setup lang="ts">
// The side chat's composer (SE-10): the main composer's frame and tools
// (images, files, quotes, the `/` palette, `@` mentions, its keys) on the side
// chat. It reuses the main composer's composables on the main session: a side
// chat is a fork of it, so its engine, project files and commands are the
// side chat's too. No queue, steer or Run options here; the model picker is
// the active tab's own (useSideChatPicker). The draft is kept per side chat tab
// (`draftKey`, sideChatTabDraftKey), in the same store as the main composer's.
// The panel keys this component by the tab, so `draftKey` may change once
// (the tab's fork returns: useSideChat moves the draft along).
import { computed, nextTick, onBeforeUnmount, onMounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  AlertTriangle, BookOpen, FileText, FolderClosed, GitPullRequest, Globe, MessageSquareText, Paperclip, Puzzle, Send, Server,
  Square, X,
} from 'lucide-vue-next'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { Button, InfoTip } from '@/components/ui'
import { autoGrowHeight } from '@/lib/autoGrow'
import { composerListAria, listboxOptionId, pointerTracker, type PointerPoint } from '@/lib/composerListbox'
import { nativeDropPoint } from '@/lib/fileTreeDnd'
import { quoteSourceLoadable } from '@/lib/liveQuoteJump'
import { fileQuote, type DraftQuote, type DraftQuoteLink } from '@/lib/quote'
import { registerQuoteComposer } from '@/lib/quoteAppend'
import { draftAfterSend, sideChatCanSend } from '@/lib/sideChat'
import { sideTurnBusy, sideTurnSettled } from '@/lib/sideChatTurn'
import { sideChatDraftQuoteLink } from '@/lib/sideChatQuoteLink'
import {
  giveBackSideChatDraft, overSideChat, registerSideChatComposer, sideChatHidesSlash, sideChatOutgoing, sideChatSlashAction,
  type SideChatSentDraft,
} from '@/lib/sideChatComposer'
import { useFeatureErrorToast } from '@/composables/useFeatureErrorToast'
import { useChatDraftsStore } from '@/stores/chatDrafts'
import ComposerMentionOverlay from './ComposerMentionOverlay.vue'
import ComposerQuoteBlock from './ComposerQuoteBlock.vue'
import ComposerRefList from './ComposerRefList.vue'
import { COMPOSER_TEXT } from './composerTextStyle'
import ComposerModelPicker from './modelPicker/ComposerModelPicker.vue'
import { useComposerAttachments } from './useComposerAttachments'
import { useComposerKeys } from './useComposerKeys'
import { useComposerMention } from './useComposerMention'
import { useComposerSlash } from './useComposerSlash'
import { useRunSession } from './useRunSession'
import { useSideChat } from './useSideChat'
import { useSideChatPicker } from './useSideChatPicker'

const props = defineProps<{ draftKey: string }>()

// The text box grows with its text up to this share of the panel's height, then scrolls.
const MAX_HEIGHT_SHARE = 0.4

const { t } = useI18n()
const { toastError } = useFeatureErrorToast()
const session = useRunSession()
const { toast, currentRun, shownHasMessage, jumpToQuote, openFile } = session
const { state, tab, side, sideTurnNow, sideBgTasks, send, stop, inWindow, quoteSideChats, jumpToSideChatQuote } = useSideChat()
const { pickerProps, onModel, onEffort, onMode, onAccount } = useSideChatPicker()
const drafts = useChatDraftsStore()

const rootEl = ref<HTMLElement | null>(null)
const composerEl = ref<HTMLTextAreaElement | null>(null)
const draft = ref('')
const draftQuotes = ref<DraftQuote[]>([])
// This composer's own send only: a held message the main turn's end sends
// (tab.sending) must not lock the box while the user types the next one.
const submitting = ref(false)
const editingMessage = computed(() => null)

const att = useComposerAttachments(session)
const { pendingImages, pendingFiles, isDraggingFile, onPickFiles, onComposerPaste, removePendingImage, removePendingFile } = att
const mention = useComposerMention(session, { composerEl, followUpInput: draft, historyEntries: session.historyEntries })
const { mentionOpen, mentionIndex, mentionItems, selectMention, mentionChipResolve, mentionRefs } = mention
const { popup: mentionPopup, isPrRef, isForeignPr, refRows, openPrInbox } = mentionRefs
const slash = useComposerSlash(session, {
  composerEl,
  followUpInput: draft,
  historyEntries: session.historyEntries,
  // Never reached: `model` and `effort` are not in this palette (sideChatHidesSlash).
  openForSlash: () => false,
  editingMessage,
})
const { slashOpen, slashIndex, selectSlash } = slash
// The rows and the keyboard's items stay one to one (useComposerSlash), so both drop the same names.
const slashItems = computed(() => slash.slashItems.value.filter((name) => !sideChatHidesSlash(name)))
const slashRows = computed(() => slash.slashRows.value.filter((row) => !sideChatHidesSlash(row.name)))
// As a session pop-out: Cmd/Ctrl+Enter only sends, it never opens the next unread session from here.
const { onComposerKeydown } = useComposerKeys({ ...session, isSessionWindow: true }, {
  pasteAsFile: att.pasteAsFile,
  slashOpen, slashItems, slashIndex, selectSlash,
  mentionOpen, mentionItems, mentionIndex, selectMention, mentionRefs,
  turnBusy: computed(() => false),
  editingMessage,
  handleQueue: () => false,
  handleSendFollowUp: submit,
})

const draftRefRows = computed(() => refRows(draft.value))
const firstSessionRow = computed(() => mentionItems.value.findIndex((item) => item.kind === 'session'))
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
const engine = computed(() => side.value?.engine ?? currentRun.value?.engine ?? '')
const attachments = computed(() => pendingImages.value.length + pendingFiles.value.length + draftQuotes.value.length)
const canSendWith = (text: string) => sideChatCanSend({
  hasSide: !!side.value, text, attachments: attachments.value, sending: !!tab.value?.sending,
  sideRunning: sideTurnBusy(sideTurnNow.value), held: tab.value?.held != null,
})
const canSend = computed(() => canSendWith(draft.value))
// Where each quote card leads (SE-51): the side chat's own answer to its log,
// a quote of the main session to the main log, as the main composer does.
const quoteLinks = computed(() => {
  const moreLoadable = quoteSourceLoadable(session)
  const ctx = { sideRunId: side.value?.id ?? null, inWindow, onScreen: shownHasMessage, moreLoadable, sideChatTabs: quoteSideChats.value }
  return new Map(draftQuotes.value.map((q) => [q.id, sideChatDraftQuoteLink(q, ctx)]))
})
function followQuote(link: DraftQuoteLink) {
  if (link.to === 'file') openFile(link.path, link.line)
  else if (link.to === 'message') void jumpToQuote(link.quote)
  else if (link.to === 'sideChat') void jumpToSideChatQuote(link.sideRunId, link.quote)
}

// This tab's stored draft, before the watch below saves it back.
const stored = drafts.get(props.draftKey)
draft.value = stored.text
for (const img of stored.images) att.pushPendingImage(img.media_type, img.data)
for (const file of stored.files) att.addPendingFile(file.path)
draftQuotes.value = stored.quotes ?? []
watch([draft, pendingImages, pendingFiles, draftQuotes], () => {
  drafts.set(props.draftKey, {
    text: draft.value,
    images: pendingImages.value.map(({ media_type, data }) => ({ media_type, data })),
    files: pendingFiles.value.map(({ name, path }) => ({ name, path })),
    quotes: draftQuotes.value,
  })
}, { deep: true })

function addQuote(q: DraftQuote) {
  if (q.excerpt.trim()) draftQuotes.value = [...draftQuotes.value, q]
}
function removeQuote(id: string) {
  draftQuotes.value = draftQuotes.value.filter((q) => q.id !== id)
}
function setQuoteNote(id: string, note: string) {
  draftQuotes.value = draftQuotes.value.map((q) => (q.id === id ? { ...q, note } : q))
}
// Quotes for this tab (appendDraftQuote with its draft key) land here while it is on screen.
onBeforeUnmount(registerQuoteComposer({
  runId: () => props.draftKey,
  append: (text, source, note) => addQuote(fileQuote(crypto.randomUUID(), text, source, note)),
  add: addQuote,
}))

// A message that did not go out comes back in front of what is typed now.
function restoreSent(sent: SideChatSentDraft) {
  draft.value = draftAfterSend(sent.text, false, draft.value)
  for (const img of sent.images) att.pushPendingImage(img.media_type, img.data)
  for (const path of sent.filePaths) att.addPendingFile(path)
  draftQuotes.value = [...sent.quotes, ...draftQuotes.value]
}
// While on screen, a failed send of this tab comes back here, even one sent
// by the instance before a switch away and back (giveBackSideChatDraft).
onBeforeUnmount(registerSideChatComposer({ key: () => props.draftKey, restore: restoreSent }))

function onComposerInput() {
  mention.detectMention()
  slash.detectSlash()
}

// Enter and the button alike: nothing while a side turn runs, a send is in
// flight or a message is held; a message that did not go out comes back whole.
async function submit(): Promise<boolean> {
  const text = draft.value
  if (!canSendWith(text)) return false
  const action = sideChatSlashAction(text, engine.value)
  if (action.kind === 'refuse') toast.info(t(action.key, action.params))
  if (action.kind !== 'send') return false
  const images = att.takePendingImages()
  const filePaths = att.takePendingFilePaths()
  const quotes = draftQuotes.value
  draftQuotes.value = []
  draft.value = ''
  const refs = mentionRefs.referenceBlocks(action.text)
  const msg = sideChatOutgoing({ text: action.text, images, filePaths, quotes }, t('run.attachFileLabel'), refs, crypto.randomUUID())
  const key = props.draftKey
  submitting.value = true
  const ok = await send(msg).finally(() => { submitting.value = false })
  // Here, or in this tab's composer now on screen, or (none) its stored draft.
  if (!ok) giveBackSideChatDraft(key, { text, images, filePaths, quotes }, drafts)
  return ok
}

function autoResize() {
  const el = composerEl.value
  if (!el) return
  const panel = rootEl.value?.parentElement?.clientHeight || window.innerHeight
  el.style.height = 'auto'
  const next = autoGrowHeight(el.scrollHeight, Math.round(panel * MAX_HEIGHT_SHARE))
  el.style.height = `${next}px`
  el.style.overflowY = el.scrollHeight > next ? 'auto' : 'hidden'
}
watch(draft, () => nextTick(autoResize))
// The cap follows the panel's height (window or split resized).
const panelObserver = new ResizeObserver(() => autoResize())
onBeforeUnmount(() => panelObserver.disconnect())

// A pasted or restored `@path` needs the project file list to show as a chip.
watch(() => draft.value.includes('@'), (hasAt) => {
  if (hasAt) void mention.ensureProjectFiles()
}, { immediate: true })
// A side turn may have made or removed files: the `@` list picks them up (the
// mention composable refreshes on the main turn's end only). At the turn's end,
// not only when background tasks let the process close.
watch(sideTurnNow, (now, was) => {
  if (sideTurnSettled(was, now)) void mention.ensureProjectFiles(true)
})

// Keep each list's keyboard row in view.
const slashListEl = ref<HTMLElement | null>(null)
watch(slashIndex, async (i) => {
  await nextTick()
  slashListEl.value?.querySelector<HTMLElement>(`[data-slash-row="${i}"]`)?.scrollIntoView({ block: 'nearest' })
})
const mentionListEl = ref<HTMLElement | null>(null)
watch(mentionIndex, async (i) => {
  await nextTick()
  mentionListEl.value?.querySelector<HTMLElement>(`[data-mention-row="${i}"]`)?.scrollIntoView({ block: 'nearest' })
})

// The panel just opened or was shown again, or the menu asked for it: type here.
watch(() => state.value?.focusSeq, () => nextTick(() => composerEl.value?.focus()), { immediate: true })

// OS file drops over the side chat panel are this composer's; the main
// composer's listener leaves them (useRunSession). Native event: the
// webview's HTML5 drop carries no paths.
let dropUnlisten: UnlistenFn | null = null
let unmounted = false
onMounted(async () => {
  autoResize()
  const panel = rootEl.value?.parentElement
  if (panel) panelObserver.observe(panel)
  const unlisten = await getCurrentWebview().onDragDropEvent((event) => {
    const p = event.payload
    const over = p.type !== 'leave' && (() => {
      const { x, y } = nativeDropPoint(p.position)
      return overSideChat(x, y)
    })()
    if (p.type === 'enter' || p.type === 'over') {
      isDraggingFile.value = over
    } else if (p.type === 'leave') {
      isDraggingFile.value = false
    } else if (p.type === 'drop') {
      isDraggingFile.value = false
      if (over) void att.addDroppedPaths(p.paths).catch((e) => toastError(e, { summary: t('errors.session.attachFailed') }))
    }
  }).catch((e) => {
    console.warn('[side chat] file drop listener failed', e)
    return null
  })
  if (unmounted) unlisten?.()
  else dropUnlisten = unlisten
})
onBeforeUnmount(() => {
  unmounted = true
  dropUnlisten?.()
})
</script>

<template>
  <div ref="rootEl" class="shrink-0 border-t border-border p-2">
    <!-- Turn over, only background tasks keep the side run live (SE-55): Send works; this ends them. -->
    <div v-if="sideTurnNow === 'waiting'" class="mb-1 flex items-center gap-2 text-xs text-muted-foreground">
      <span class="min-w-0 flex-1 truncate">{{ t('run.sideChat.waitingBackground', { count: sideBgTasks }) }}</span>
      <!-- Not while a Send goes out: the turn it starts would be killed. -->
      <Button variant="ghost" size="sm" class="shrink-0" :title="t('run.sideChat.stopBackgroundTip')" :disabled="!!tab?.sending" @click="stop">
        {{ t('run.sideChat.stopBackground') }}
      </Button>
    </div>
    <div class="relative">
      <!-- Slash-command palette (anchored above the textarea) -->
      <div
        v-if="slashOpen && slashItems.length"
        ref="slashListEl"
        class="absolute bottom-full left-0 mb-1 max-h-60 w-72 max-w-full overflow-y-auto rounded-md border border-popover-border bg-popover shadow-lg z-20"
      >
        <ul :id="slashListId" role="listbox" :aria-label="t('run.slashListLabel')" class="py-1 text-xs">
          <li
            v-for="(row, i) in slashRows"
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
            <span class="truncate">{{ row.name }}</span>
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
              <MessageSquareText class="h-3.5 w-3.5 shrink-0 opacity-60" />
              <span class="truncate font-sans">{{ item.session.title || t('palette.untitledSession') }}</span>
              <span class="ml-auto shrink-0 text-muted-foreground">{{ item.session.short }}</span>
              <span v-if="item.session.archived" class="shrink-0 font-sans text-2xs text-muted-foreground">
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

      <!-- Quote cards: sent ahead of the message as blockquotes, each with an optional note -->
      <ComposerQuoteBlock
        v-if="draftQuotes.length"
        :quotes="draftQuotes"
        :links="quoteLinks"
        hide-dead-jump
        :run-id="side?.id ?? null"
        :sending="submitting"
        @remove="removeQuote"
        @set-note="setQuoteNote"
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

      <!-- Attached files referenced by path -->
      <div v-if="pendingFiles.length" class="flex flex-wrap gap-1.5 mb-2">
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
      </div>

      <!-- Prompt input card: textarea on top, controls below (as the main composer) -->
      <div class="relative rounded-lg border border-input bg-card focus-within:ring-1 focus-within:ring-ring transition-colors">
        <div
          v-if="isDraggingFile"
          class="absolute inset-0 z-10 flex items-center justify-center gap-2 rounded-lg border-2 border-dashed border-primary bg-primary/10 text-xs font-medium text-primary pointer-events-none"
        >
          <Paperclip class="h-4 w-4" />
          {{ t('run.dropFileToAttach') }}
        </div>
        <div class="chat-text relative">
          <ComposerMentionOverlay :text="draft" :textarea="composerEl" :resolve="mentionChipResolve" :is-pr-ref="isPrRef" />
          <textarea
            ref="composerEl"
            v-model="draft"
            rows="3"
            :placeholder="t('run.sideChat.placeholder')"
            :aria-label="t('run.sideChat.placeholder')"
            :aria-controls="listAria.controls"
            :aria-activedescendant="listAria.activeDescendant"
            :class="[COMPOSER_TEXT, 'relative z-[1] w-full resize-none bg-transparent focus:outline-none']"
            :disabled="submitting"
            @keydown="onComposerKeydown"
            @input="onComposerInput"
            @click="onComposerInput"
            @compositionend="onComposerInput"
            @paste="onComposerPaste"
            @blur="mentionOpen = false; slashOpen = false"
          />
        </div>
        <ComposerRefList :rows="draftRefRows" />

        <div class="flex items-center gap-1.5 border-t border-border px-2 py-1.5">
          <Button
            variant="ghost"
            size="icon"
            class="shrink-0"
            :disabled="submitting"
            :title="t('run.attachFile')"
            :aria-label="t('run.attachFile')"
            @click="onPickFiles"
          >
            <Paperclip class="h-3.5 w-3.5" />
          </Button>
          <ComposerModelPicker
            v-bind="pickerProps"
            side-chat
            align="right"
            @select-model="onModel"
            @select-effort="onEffort"
            @select-account="onAccount"
            @select-mode="onMode"
          />
          <span class="flex-1" />
          <Button v-if="sideTurnBusy(sideTurnNow)" variant="outline" class="shrink-0" @click="stop">
            <Square class="h-4 w-4" fill="currentColor" />{{ t('run.sideChat.stop') }}
          </Button>
          <Button
            v-else
            class="shrink-0"
            :title="sideTurnNow === 'waiting' ? t('run.sendNowTitle') : t('run.sideChat.keysHint')"
            :disabled="!canSend"
            @click="submit"
          >
            <Send class="h-3.5 w-3.5" />{{ t('run.sideChat.send') }}
          </Button>
        </div>
      </div>
    </div>
  </div>
</template>
