<script setup lang="ts">
import { ref, shallowRef, computed, watch, nextTick, onBeforeUnmount, toRaw, type Directive } from 'vue'
import { useI18n } from 'vue-i18n'
import { ChevronRight, Sparkles, Cpu, AlertTriangle, Info, FileText, Archive, BookOpen, BellRing } from 'lucide-vue-next'
import type { LiveStatus, StreamEntry } from '@/lib/streamEvents'
import { vMermaid } from '@/lib/mermaid'
import { vCopyCode } from '@/lib/copyCode'
import { vLiveHtml } from '@/lib/liveHtml'
import { bashInfo, isBash, isEditTool } from '@/lib/streamLogTools'
import IdeContextChip from './IdeContextChip.vue'
import SentQuoteCard from './SentQuoteCard.vue'
import SentRefGroup from './SentRefGroup.vue'
import MsgActions, { type MsgActionsState } from './sessions/MsgActions.vue'
import TurnActivityHeader from './sessions/TurnActivityHeader.vue'
import SubagentLateMark from './sessions/SubagentLateMark.vue'
import AsyncQuestionCard from './sessions/AsyncQuestionCard.vue'
import StreamingText from './StreamingText.vue'
import WorkerResultCards from './conductor/WorkerResultCards.vue'
import TurnCutMark from './sessions/TurnCutMark.vue'
import TurnFailureCard from './sessions/TurnFailureCard.vue'
import AutoCompactMark from './sessions/AutoCompactMark.vue'
import AutoModeUncheckedNote from './sessions/AutoModeUncheckedNote.vue'
import ThinkingBlock from './sessions/ThinkingBlock.vue'
import LocalCommandMark from './sessions/LocalCommandMark.vue'
import PromptImages from './sessions/PromptImages.vue'
import StreamBashEditCard from './sessions/StreamBashEditCard.vue'
import StreamToolEntry from './sessions/StreamToolEntry.vue'
import { CollapsibleMessage } from '@/components/ui'
import { pickSurface, quoteTargetFor } from '@/lib/selectionSurface'
import { selectionHost, selectionQuoteNote, selectionSurfaces, surfaceEls } from '@/composables/useSelectionSurface'
import { answerAnchorAt, turnActionText, turnFooters, turnPromptAt, type TurnAction, type TurnFooter } from '@/lib/turnActions'
import {
  activityMatches, activityOpen, subagentFindHits, turnActivity, type TurnActivity, type TurnActivityMap,
} from '@/lib/turnActivity'
import { subagentGroups } from '@/lib/subagentGroups'
// A namespace the script uses too: vue-tsc 2.2 skips v-memo on a <template v-for>,
// so a name used only there reads as unused (TS6133).
import * as streamEntryMemo from '@/lib/streamEntryMemo'
import { failureRows as turnFailureRows, formatTokens } from '@/lib/turnFailureRows'
import { thinkingFindHits } from '@/lib/thinkingFold'
import { applyStepsCommand } from '@/lib/stepsCommand'
import { hasThinkingText } from '@/lib/turnModel'
import { sentBubbleView, type QuoteCard, type QuoteSetView, type RunQuote } from '@/lib/quote'
import { useSentPromptBlocks } from './useSentPromptBlocks'
import { QUOTE_BLOCK_ATTR, QUOTE_PROMPT_ATTR, QUOTE_SRC_ATTR, type QuoteAnchor } from '@/lib/quoteAnchor'
import type { PathChecker } from '@/lib/fileLinks'
import { useStreamLogLinks } from '@/composables/useStreamLogLinks'
import { useEntryHeights } from '@/composables/useEntryHeights'
import { useStreamLogDesktop } from './streamLogDesktop'

const { t, locale } = useI18n()
const desktop = useStreamLogDesktop()
const promptBlocks = useSentPromptBlocks()
const vInlineHtml: Directive = desktop?.inlineHtml ?? {}

const props = defineProps<{
  entries: StreamEntry[]
  running?: boolean
  /** An API retry or compaction in progress: shown in place of "thinking". */
  liveStatus?: LiveStatus | null
  /** `skipCache` bypasses the memo for text that is still growing — see below. */
  renderText: (md: string, skipCache?: boolean) => string
  /** Resolve a raw inline-code token to a project file path, or null. */
  fileMatcher?: (raw: string) => string | null
  /** Whether a link the matcher doesn't know names a real file (asked on click). */
  fileExists?: (path: string) => Promise<boolean>
  /** Bumped when the project file list reloads or `pathChecker` is cleared, so finalized entries re-link. */
  fileListVersion?: number
  /** Asks whether bare paths in prose and prompts name real files (batched, cached). */
  pathChecker?: PathChecker
  /** The project folder: the right-click menu on a file link acts on files in it. */
  projectPath?: string | null
  /** The run whose log this is: tool-result images saved in its folder resolve against it. */
  runId?: string | null
  /** No row of buttons under each turn (the whole-turn fullscreen nests a log). */
  noTurnActions?: boolean
  /** Fold each turn's tool calls, thinking and commentary under one header. */
  groupSteps?: boolean
  /** The viewer's last "expand / fold all" click: applies once, to the blocks shown then. */
  stepsCommand?: { open: boolean; seq: number }
  /** The ⌘F query while the bar is open, so a folded block holding a match opens. */
  findQuery?: string
  findCaseSensitive?: boolean
  zenHidden?: ReadonlySet<number>
  /** Structured quotes of the prompts here, by `quoteSet` (UX-29): cards on the bubble. */
  quoteSets?: ReadonlyMap<string, QuoteSetView>
  /** A quote's source being jumped to: its message (id) opens if folded. `seq` re-triggers. */
  quoteReveal?: { id: string; seq: number } | null
  /** The agents panel asks to show an Agent card (UX-111). `seq` re-triggers. */
  agentCardJump?: { card: number; seq: number } | null
  /** Late marks open their sub-agent in the agents panel (UX-112). */
  openSubagent?: (key: string) => void
}>()

const emit = defineEmits<{
  (e: 'open-file', path: string, line?: number | null): void
  (e: 'open-url', url: string): void
  (e: 'quote-jump', quote: RunQuote): void
}>()

// Per-entry expand state for compaction-summary dividers (collapsed by default).
const expandedCompacts = ref(new Set<number>())
function toggleCompact(i: number) {
  const next = new Set(expandedCompacts.value)
  if (next.has(i)) next.delete(i)
  else next.add(i)
  expandedCompacts.value = next
}

const { vFileLinks, onProseClick, linkMenu, onLinkContextMenu, promptPathsVersion, userSegments } = useStreamLogLinks(props, emit)

// Per-entry "copied" flash for the command copy button.
const copiedCmd = ref<Record<number, boolean>>({})
const copyTimers = new Set<ReturnType<typeof setTimeout>>()
async function copyCommand(i: number, input: unknown) {
  try {
    await navigator.clipboard.writeText(bashInfo(input).command)
    copiedCmd.value[i] = true
    const timer = setTimeout(() => { copyTimers.delete(timer); copiedCmd.value[i] = false }, 1500)
    copyTimers.add(timer)
  } catch {
    // Clipboard denied — ignore silently.
  }
}

// Only overly long user messages get collapsed; assistant replies always render
// in full. The most recent user turn is what the user is actively working with,
// so it stays expanded — older user turns collapse if they overflow.
const expandedMessageIndices = computed(() => {
  const indices = new Set<number>()
  for (let i = props.entries.length - 1; i >= 0; i--) {
    if (props.entries[i].kind === 'user') {
      indices.add(i)
      break
    }
  }
  return indices
})

const expanded = ref<Record<number, boolean>>({})
let toolsSeen: readonly StreamEntry[] | null = null
let toolsSeenLength = 0

watch(
  [() => props.entries, () => props.entries.length],
  () => {
    const list = toRaw(props.entries)
    if (!streamEntryMemo.extendsSeen(toolsSeen, toolsSeenLength, list)) {
      expandedCompacts.value = new Set()
      copiedCmd.value = {}
    }
    expanded.value = streamEntryMemo.openToolCards(toolsSeen, toolsSeenLength, list, expanded.value)
    toolsSeen = list
    toolsSeenLength = list.length
  },
  { immediate: true }
)

function toggle(i: number) {
  expanded.value[i] = !expanded.value[i]
}

// Muted badge colors per diagnostic level — calm, not alarming.
function logBadgeClass(level: string): string {
  switch (level) {
    case 'warn': return 'text-warning bg-warning/10'
    case 'error': return 'text-destructive bg-destructive/10'
    case 'debug':
    case 'trace': return 'text-foreground/40 bg-foreground/5'
    default: return 'text-info bg-info/10'
  }
}

const lastEntryIsResult = computed(() => {
  const last = props.entries[props.entries.length - 1]
  return last?.kind === 'result'
})

const liveStatusText = computed(() => {
  const s = props.liveStatus
  if (!s) return ''
  if (s.kind === 'compacting') return t('streamLog.live.compacting')
  const args = { attempt: s.attempt, max: s.maxRetries, secs: Math.ceil(s.delayMs / 1000) }
  // Codex names no delay: leave the wait out rather than show "waiting 0s".
  if (s.delayMs <= 0) {
    return s.errorStatus !== null
      ? t('streamLog.live.retryNowStatus', { ...args, status: s.errorStatus })
      : t('streamLog.live.retryNow', args)
  }
  return s.errorStatus !== null
    ? t('streamLog.live.retryStatus', { ...args, status: s.errorStatus })
    : t('streamLog.live.retry', args)
})

function compactTokensText(e: Extract<StreamEntry, { kind: 'compact' }>): string {
  if (!e.preTokens) return ''
  const tokens = e.postTokens ? `${formatTokens(e.preTokens)} → ${formatTokens(e.postTokens)}` : formatTokens(e.preTokens)
  return t('streamLog.tokensSuffix', { tokens })
}

// The log's root: the entry heights watch its width; the turn buttons find their surface from it.
const rootEl = ref<HTMLElement | null>(null)
const { vEntrySize } = useEntryHeights(rootEl)

// ── Quote cards on a sent prompt (UX-29) ─────────────────────────────────────
// The prompt's text starts with its quotes as a blockquote (that is what the
// model got); with the cards shown, the bubble drops that part.
function quoteSetOf(e: StreamEntry): QuoteSetView | null {
  return e.kind === 'user' && e.quoteSet ? props.quoteSets?.get(e.quoteSet) ?? null : null
}
function bubbleOf(e: Extract<StreamEntry, { kind: 'user' }>) {
  return sentBubbleView(e.text, quoteSetOf(e))
}
function openQuote(card: QuoteCard) {
  if (!card.jumpable) return
  const q = card.quote
  if (q.kind === 'file' && q.path) emit('open-file', q.path, q.side === 'old' ? null : q.line_start)
  else emit('quote-jump', q)
}

// The text entry being streamed: StreamingText.vue types it out.
const streamingTextIndex = computed(() => {
  const list = props.entries
  for (let i = list.length - 1; i >= Math.max(0, list.length - 50); i--) {
    const e = list[i]
    if (e.kind === 'text' && e.streaming) return i
  }
  return -1
})

onBeforeUnmount(() => {
  for (const t of copyTimers) clearTimeout(t)
})

// ── Row of buttons under each turn (Copy · Quote · Fullscreen · …) ──────────
// Only where a selection host exists (the desktop app, not the controller web
// client). The selection surface declared around this log (RunView's output)
// decides where a quote and a saved note go — the same place as for a
// selection in it.
const owner = computed(() => {
  const el = rootEl.value
  return el ? pickSurface(selectionSurfaces, surfaceEls, el, el) : null
})
const turnActionsOn = computed(() => !!selectionHost.value && !props.noTurnActions)

// Recomputed when an entry is added, not per streamed chunk: the running turn,
// whose text is still growing, is never read here.
const footers = computed(() =>
  turnActionsOn.value ? turnFooters(props.entries, !!props.running) : new Map<number, TurnFooter>(),
)
const failureRows = computed(() => turnFailureRows(props.entries))

const msgActionsState: MsgActionsState = {
  isOn: (id) => selectionHost.value?.isOn(id) ?? false,
  quoteLabel: computed(() => quoteTargetFor(owner.value, 'quote')?.label ?? null),
  quoteMainLabel: computed(() => quoteTargetFor(owner.value, 'quoteMain')?.label ?? null),
  canSaveNote: computed(() => !!owner.value?.allow.saveNote && !!owner.value.capture),
  canRewind: (turn) => owner.value?.rewind?.()?.available(turn) ?? false,
  canFork: () => !!owner.value?.fork?.(),
  canEditResend: (turn) => owner.value?.editResend?.()?.available(turn) ?? false,
  bookmarked: (promptAt, side) => owner.value?.bookmarks?.()?.marked(promptAt, side) ?? null,
  surface: () => owner.value,
}

interface Fullscreen {
  title: string
  /** The message, as copied: raw text of a question, markdown of an answer. */
  text: string
  /** Question: shown as typed, like its bubble. */
  plain?: boolean
  /** Whole turn: the answer's entries, tool calls included. */
  entries?: StreamEntry[]
}
const fullscreen = ref<Fullscreen | null>(null)

// The Quote under an answer points at the answer's first message: the whole
// message (start = end), as the quote is the whole answer.
function answerAnchor(f: TurnFooter): QuoteAnchor | null {
  const e = props.entries[answerAnchorAt(props.entries, f.from, f.to, activity.value.memberOf)]
  return e?.kind === 'text' && e.mid ? { entryId: e.mid, block: e.block ?? 0, start: 0, end: 0 } : null
}

async function runTurnAction(i: number, action: TurnAction, from: DOMRect): Promise<boolean> {
  const f = footers.value.get(i)
  if (!f) return false
  const e = props.entries[i]
  const question = f.side === 'question'
  const text = turnActionText(props.entries, f, action, activity.value.memberOf)
  switch (action) {
    case 'copy':
      try {
        await navigator.clipboard.writeText(text)
        return true
      } catch {
        return false // clipboard denied
      }
    case 'quote':
    case 'quoteMain': {
      // Through the Quote popover (SelectionToolbar), opened at the button, for a note first.
      const target = quoteTargetFor(owner.value, action)
      if (owner.value && target) {
        selectionQuoteNote.value = {
          surface: owner.value,
          target,
          text,
          anchor: question ? null : answerAnchor(f),
          at: { left: from.left, top: from.top, bottom: from.bottom },
        }
      }
      break
    }
    case 'fullscreen':
      fullscreen.value = { title: t(question ? 'streamLog.turn.questionTitle' : 'streamLog.turn.answerTitle'), text, plain: question }
      break
    case 'fullscreenTurn':
      fullscreen.value = { title: t('streamLog.turn.turnTitle'), text, entries: props.entries.slice(f.from, f.to + 1) }
      break
    case 'saveNote':
      if (owner.value) selectionHost.value?.saveNote(owner.value, text)
      break
    case 'rewind':
      if (f.rewindTurn !== null) owner.value?.rewind?.()?.start(f.rewindTurn)
      break
    case 'fork':
      owner.value?.fork?.()?.start(turnPromptAt(f))
      break
    case 'editResend':
    case 'resend':
      // The prompt as sent and its saved quotes; the composer splits them.
      if (f.rewindTurn !== null && e.kind === 'user') {
        owner.value?.editResend?.()?.start(f.rewindTurn, i, {
          text: e.text,
          quotes: quoteSetOf(e)?.cards.map((c) => c.quote) ?? [],
          images: e.images,
        }, { autoSend: action === 'resend' })
      }
      break
    case 'bookmark':
      owner.value?.bookmarks?.()?.toggle(turnPromptAt(f), f.side)
      break
  }
  return false
}

// ── Folded turn work (tool calls · thinking · file edits) ─────────────────────
// lib/turnActivity decides which entries fold; the header sits above a block's
// first entry and folded entries are simply not rendered, so every other entry
// (prompts with their `data-user-turn` landmark, the text, the rows of buttons)
// keeps its place in this flat list.
const NO_ACTIVITY: TurnActivityMap = { blocks: [], memberOf: new Map(), headerAt: new Map() }
const activity = computed(() =>
  props.groupSteps ? turnActivity(props.entries, !!props.running) : NO_ACTIVITY,
)

// The reader's open / closed choice per block, keyed by the block's turn prompt
// (by identity, not index: older history prepended shifts every index).
const blockIds = new WeakMap<object, number>()
let nextBlockId = 0
function blockId(b: TurnActivity): number {
  const key = toRaw(props.entries[b.keyAt]) as object
  let id = blockIds.get(key)
  if (id === undefined) {
    id = nextBlockId++
    blockIds.set(key, id)
  }
  return id
}
const blockChoice = ref<Record<number, boolean>>({})
const thinkingOpened = shallowRef(new WeakSet<object>())
watch(() => props.stepsCommand?.seq, () => {
  const cmd = props.stepsCommand
  if (!cmd) return
  const r = applyStepsCommand(activity.value.blocks.map(blockId), toRaw(props.entries), cmd.open)
  blockChoice.value = r.choice
  thinkingOpened.value = r.thinking
})

// Blocks whose visible text holds the ⌘F query: they open so the in-page
// highlight (which searches the DOM) can reach the match.
const findHits = computed(() => {
  const hits = new Set<number>()
  const q = props.findQuery
  if (!q) return hits
  activity.value.blocks.forEach((b, bi) => {
    if (activityMatches(props.entries, b, q, !!props.findCaseSensitive)) hits.add(bi)
  })
  return hits
})
// A search beats an earlier "close": drop the choice on blocks it hits, so the
// reader can still close one again while the bar is open.
watch(findHits, (hits) => {
  const next = { ...blockChoice.value }
  let changed = false
  for (const bi of hits) {
    const id = blockId(activity.value.blocks[bi])
    if (id in next) {
      delete next[id]
      changed = true
    }
  }
  if (changed) blockChoice.value = next
})
// Thinking folds inside an open block too: a hit in its text opens it.
const thinkingHits = computed(() => thinkingFindHits(props.entries, props.findQuery, !!props.findCaseSensitive))

const blockOpen = computed(() =>
  activity.value.blocks.map((b, bi) =>
    activityOpen({
      choice: blockChoice.value[blockId(b)],
      findHit: findHits.value.has(bi),
    }),
  ),
)

function toggleBlock(bi: number) {
  const b = activity.value.blocks[bi]
  if (b) blockChoice.value = { ...blockChoice.value, [blockId(b)]: !blockOpen.value[bi] }
}

watch(() => props.agentCardJump, (j) => { if (j) jumpToCard(j.card) })

// Jumping to a quote's source: open the block its message is folded in.
watch(() => props.quoteReveal, (r) => {
  if (!r) return
  const next = { ...blockChoice.value }
  let changed = false
  props.entries.forEach((e, i) => {
    if (e.kind !== 'text' || e.mid !== r.id) return
    const bi = activity.value.memberOf.get(i)
    if (bi === undefined || blockOpen.value[bi]) return
    next[blockId(activity.value.blocks[bi])] = true
    changed = true
  })
  if (changed) blockChoice.value = next
})

// A subagent's entries show inside its Agent card (lib/subagentGroups), never in the list.
const subagents = computed(() => subagentGroups(props.entries))
const subagentFind = computed(() =>
  subagentFindHits(props.entries, subagents.value.childrenOf, props.findQuery, !!props.findCaseSensitive),
)

// A late subagent step's pointer: open the card and the block it folds in, then scroll to it.
function jumpToCard(card: number) {
  expanded.value[card] = true
  const bi = activity.value.memberOf.get(card)
  if (bi !== undefined && !blockOpen.value[bi]) toggleBlock(bi)
  void nextTick(() => rootEl.value?.querySelector(`[data-agent-card="${card}"]`)?.scrollIntoView({ block: 'start' }))
}

// What the entries read, for their v-memo (lib/streamEntryMemo). Read during
// render, so a change to any of it re-runs the render and the memo check.
// renderText keeps its identity but returns escaped text until markdown-it loads.
const renderSample = computed(() => props.renderText('x'))
const memoView = computed<streamEntryMemo.EntryMemoView>(() => ({
  entries: props.entries, running: !!props.running, locale: locale.value,
  activity: activity.value, blockOpen: blockOpen.value, subagents: subagents.value,
  subagentFind: subagentFind.value, thinkingHits: thinkingHits.value, footers: footers.value, failureRows: failureRows.value,
  expanded: expanded.value, copiedCmd: copiedCmd.value, expandedCompacts: expandedCompacts.value,
  expandedMessages: expandedMessageIndices.value, streamingTextIndex: streamingTextIndex.value,
  stepsSeq: props.stepsCommand?.seq,
  thinkingOpened: (e) => thinkingOpened.value.has(toRaw(e)), quoteSets: props.quoteSets,
  fileListVersion: props.fileListVersion, promptPathsVersion: promptPathsVersion.value,
  renderText: props.renderText, renderSample: renderSample.value, fileMatcher: props.fileMatcher, pathChecker: props.pathChecker,
  runId: props.runId, canOpenSubagent: !!props.openSubagent, zenHidden: props.zenHidden,
}))
const isFolded = (i: number) => streamEntryMemo.entryFolded(memoView.value, i)
const stepClass = (i: number) => streamEntryMemo.entryStepClass(memoView.value, i)
</script>

<template>
  <div ref="rootEl" class="space-y-3" @contextmenu="onLinkContextMenu">
    <!-- v-memo on the v-for itself: one memo per entry, so a streamed chunk
         re-renders only the entries whose deps changed. Deps live in
         lib/streamEntryMemo: a value this markup reads must be added there.
         The rule below misses that Vue compiles v-memo on a v-for template. -->
    <!-- eslint-disable-next-line vue/no-useless-template-attributes -->
    <template v-for="(entry, i) in entries" :key="i" v-memo="streamEntryMemo.entryMemo(memoView, entry, i)">
      <!-- `stream-entry` opts the entry into `content-visibility: auto` so WebKit
           skips layout+paint while it is off-screen, keeping the reflow cost of
           each streamed chunk proportional to what's on screen. It takes effect
           only once `v-entry-size` has measured the entry (so the skipped entry
           reserves the height it really had) and only WHILE THE RUN IS LIVE.
           Reading a finished run is pure scrolling: a skipped entry must be laid
           out again from scratch when it re-enters the viewport, which stutters.
           The last entry is excluded while streaming: its height changes every
           chunk, so the placeholder would thrash. -->
      <!-- Header of the turn's folded work, above its first step. Open, it
           hugs the rail the steps hang from. -->
      <div
        v-if="activity.headerAt.has(i)"
        :class="{ 'turn-activity-open': blockOpen[activity.headerAt.get(i)!] }"
      >
        <TurnActivityHeader
          :block="activity.blocks[activity.headerAt.get(i)!]"
          :open="blockOpen[activity.headerAt.get(i)!]"
          @toggle="toggleBlock(activity.headerAt.get(i)!)"
        />
      </div>
      <!-- `data-user-turn` marks the reader's landmarks: the turn navigator in
           RunView walks these to jump between the user's own messages. On the
           wrapper, not the bubble, so the jump lands on the top of the turn.
           Prompts never fold, so the landmarks are always there. A thinking
           block with no text (only a signature) shows nothing, nor does a failed
           result its turn's mark stands for, unless it carries the turn's buttons. -->
      <SubagentLateMark v-if="subagents.lateAt.has(i)" :entries="entries" :card="subagents.lateAt.get(i)!" :children="subagents.childrenOf.get(subagents.lateAt.get(i)!)!" @jump="jumpToCard(subagents.lateAt.get(i)!)" :can-open="!!openSubagent" @open="openSubagent?.($event)" />
      <template v-if="!isFolded(i) && (entry.kind !== 'thinking' || hasThinkingText(entry)) && !(failureRows.cutOf.has(i) && !footers.has(i))">
      <div
        v-entry-size v-show="!zenHidden?.has(i)" :data-entry="i"
        :data-user-turn="entry.kind === 'user' ? i : undefined"
        :class="{ 'stream-entry': running && i !== entries.length - 1, 'turn-step-wrap': stepClass(i) === 'turn-step' }"
      >
      <div :class="[stepClass(i), activity.blocks[activity.memberOf.get(i)!]?.narration.includes(i) && '*:opacity-75']">
      <!-- System init banner -->
      <div
        v-if="entry.kind === 'system'"
        class="flex items-center gap-2 text-2xs font-mono text-foreground/40 border-b border-border pb-2"
      >
        <Cpu class="h-3 w-3" />
        <span>{{ t('streamLog.session') }}</span>
        <span v-if="entry.model" class="text-foreground/70">{{ entry.model }}</span>
        <span v-if="entry.tools?.length" class="text-foreground/30">· {{ t('streamLog.tools', { count: entry.tools.length }) }}</span>
      </div>

      <!-- User follow-up — right-aligned chat bubble -->
      <div v-else-if="entry.kind === 'user'" class="flex justify-end items-end gap-2 pl-10 my-1">
        <div
          class="min-w-0 max-w-[82%] rounded-lg bg-secondary border border-border px-3 py-2.5 text-md leading-[1.6] text-foreground [overflow-wrap:anywhere]"
        >
          <div
            v-if="entry.ideContext?.length"
            class="mb-2 pb-2 border-b border-border flex flex-col items-end"
          >
            <IdeContextChip :items="entry.ideContext" variant="inside" @open-file="(p) => emit('open-file', p)" />
          </div>
          <!-- Its structured quotes (UX-29): cards leading to the source. -->
          <ol v-if="bubbleOf(entry).cards.length" class="mb-2 flex flex-col gap-2">
            <li v-for="(card, ci) in bubbleOf(entry).cards" :key="card.quote.id">
              <SentQuoteCard :card="card" :index="ci" @open="openQuote(card)" />
            </li>
          </ol>
          <PromptImages
            v-if="entry.images && entry.images.length"
            :images="entry.images"
            :class="bubbleOf(entry).text ? 'mb-2' : ''"
          />
          <CollapsibleMessage v-if="bubbleOf(entry).text" :max-height="256" fade="hsl(var(--secondary))" :disabled="expandedMessageIndices.has(i)">
            <div :[QUOTE_PROMPT_ATTR]="i" class="min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]"><div
                v-for="(blk, bi) in promptBlocks(bubbleOf(entry).text)"
                :key="bi"
                :class="{ 'user-quote': blk.quote, 'mt-3 first:mt-0': blk.refs }"
              ><SentRefGroup v-if="blk.refs" :group="blk.refs" :run-id="runId" @open-file="(p, l) => emit('open-file', p, l)" /><template
                v-for="(seg, si) in userSegments(blk.text)"
                :key="si"
              ><span
                  v-if="seg.path"
                  class="inline-flex max-w-full items-center gap-1 align-baseline rounded border border-border bg-card px-1.5 font-mono text-xs text-foreground no-underline cursor-pointer hover:bg-primary/10 hover:border-primary/40 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring"
                  :title="t('streamLog.openFile', { path: seg.path })"
                  :data-file-path="seg.path"
                  role="button"
                  tabindex="0"
                  @click="emit('open-file', seg.path!, seg.line)"
                  @keydown.enter.prevent="emit('open-file', seg.path!, seg.line)"
                ><FileText class="h-3.5 w-3.5 shrink-0 text-muted-foreground" /><span class="min-w-0 truncate">{{ seg.text }}</span></span><template v-else>{{ seg.text }}</template></template></div></div>
          </CollapsibleMessage>
        </div>
      </div>

      <!-- IDE context — file the editor auto-attached to the turn (opened file
           or selection). A subtle chip, not a chat bubble: the user didn't type
           it. The filename opens the file in the viewer. -->
      <div v-else-if="entry.kind === 'ide-context'" class="flex justify-end pl-10 -my-0.5">
        <IdeContextChip :items="entry.items" variant="standalone" @open-file="(p) => emit('open-file', p)" />
      </div>

      <!-- Compaction summary: a divider, expandable -->
      <div v-else-if="entry.kind === 'compact'" class="my-3">
        <div class="flex items-center gap-2 text-foreground/40">
          <span class="h-px flex-1 bg-border" />
          <button
            class="inline-flex items-center gap-1.5 text-2xs font-medium uppercase tracking-wide hover:text-foreground/70 transition-colors"
            :title="entry.summary ? (expandedCompacts.has(i) ? t('streamLog.hideSummary') : t('streamLog.showSummary')) : undefined"
            @click="entry.summary && toggleCompact(i)"
          >
            <Archive class="h-3 w-3" />
            {{ t('streamLog.contextCompacted') }}
            <span v-if="entry.preTokens" class="font-mono normal-case tracking-normal tabular-nums">{{ compactTokensText(entry) }}</span>
            <ChevronRight v-if="entry.summary" class="h-3 w-3 transition-transform" :class="expandedCompacts.has(i) ? 'rotate-90' : ''" />
          </button>
          <span class="h-px flex-1 bg-border" />
        </div>
        <div
          v-if="expandedCompacts.has(i) && entry.summary"
          v-file-links
          v-mermaid
          v-copy-code
          v-html="renderText(entry.summary)"
          class="markdown-output mt-2 text-xs leading-relaxed text-foreground/70 bg-muted/40 border border-border rounded-lg px-3 py-2.5"
          @click="onProseClick"
        />
      </div>

      <LocalCommandMark v-else-if="entry.kind === 'command'" :name="entry.name" :args="entry.args" :stdout="entry.stdout" :stdout-more="entry.stdoutMore" />

      <component :is="desktop?.WorkerResultCards ?? WorkerResultCards" v-else-if="entry.kind === 'worker_results'" :workers="entry.workers" :nudge="entry.nudge" />
      <TurnCutMark v-else-if="entry.kind === 'turn_cut'" :cut="entry" :stats="failureRows.statsOf.get(i)" />
      <AutoCompactMark v-else-if="entry.kind === 'auto_compact'" />
      <!-- Harness-injected message (skill, nudge, meta): a slim marker the user can expand. -->
      <div v-else-if="entry.kind === 'injected'" class="my-1.5 flex flex-col items-start gap-1">
        <button
          class="inline-flex items-center gap-1.5 rounded-full bg-muted/60 border border-border px-2.5 py-1 text-2xs text-foreground/60 hover:text-foreground/80 transition-colors"
          :title="expandedCompacts.has(i) ? t('streamLog.hideInjected') : t('streamLog.showInjected')"
          @click="toggleCompact(i)"
        >
          <BookOpen v-if="entry.source === 'skill'" class="h-3 w-3" />
          <BellRing v-else-if="entry.source === 'session'" class="h-3 w-3" />
          <Info v-else class="h-3 w-3" />
          <span>{{ t(`streamLog.injected.${entry.source}`) }}</span>
          <span v-if="entry.label" class="font-mono font-medium text-foreground/75">{{ entry.label }}</span>
          <ChevronRight class="h-3 w-3 transition-transform" :class="expandedCompacts.has(i) ? 'rotate-90' : ''" />
        </button>
        <div
          v-if="expandedCompacts.has(i)"
          v-file-links
          v-mermaid
          v-copy-code
          v-html="renderText(entry.text)"
          class="markdown-output w-full mt-1 text-xs leading-relaxed text-foreground/70 bg-muted/40 border border-border rounded-lg px-3 py-2.5"
          @click="onProseClick"
        />
      </div>

      <!-- Assistant text, never collapsed (a Codex question: its card). renderText's
           2nd arg skips the markdown memo while streaming: each chunk is a new
           key that would only evict entries re-read on scroll.
           `data-quote-*`: the anchor of a quote taken from here (lib/quoteAnchor). -->
      <AsyncQuestionCard v-else-if="entry.kind === 'text'" :entries="entries" :at="i" :run-id="runId">
        <StreamingText v-slot="{ shown, live }" :entry="entry" :active="i === streamingTextIndex" :live="(running && i === entries.length - 1) || !!entry.streaming">
          <div
            v-file-links
            v-mermaid
            v-copy-code
            v-inline-html="{ runId, live }"
            v-bind="entry.mid ? { [QUOTE_SRC_ATTR]: entry.mid, [QUOTE_BLOCK_ATTR]: entry.block ?? 0 } : {}"
            v-live-html="renderText(shown, live)"
            class="markdown-output text-sm leading-relaxed text-foreground"
            @click="onProseClick"
          />
        </StreamingText>
      </AsyncQuestionCard>

      <ThinkingBlock v-else-if="entry.kind === 'thinking'" :text="entry.text" :streaming="!!entry.streaming" :find-hit="thinkingHits.has(i)" :expand-all="thinkingOpened.has(toRaw(entry))" :reset-seq="stepsCommand?.seq" />

      <!-- Tool cards: Bash and Edit, then every other tool, in this order. They read only
           their props and emit: every value of the memo above that their markup reads is
           a prop, so the memo still decides when a card renders. -->
      <StreamBashEditCard
        v-else-if="entry.kind === 'tool' && (isBash(entry.name) || isEditTool(entry.name))"
        :entry="entry" :open="expanded[i]" :copied="copiedCmd[i]" :run-id="runId" :desktop="desktop"
        @toggle="toggle(i)" @copy="copyCommand(i, entry.input)" @open-file="(p, l) => emit('open-file', p, l)"
      />
      <StreamToolEntry
        v-else-if="entry.kind === 'tool'"
        :entry="entry" :at="i" :open="expanded[i]" :entries="entries"
        :children="subagents.childrenOf.get(i)" :find-rows="subagentFind.get(i)"
        :run-id="runId" :render-text="renderText" :render-sample="renderSample" :file-list-version="fileListVersion"
        :file-matcher="fileMatcher" :path-checker="pathChecker" :file-exists="fileExists"
        @toggle="toggle(i)" @open-file="(p, l) => emit('open-file', p, l)" @open-url="(u) => emit('open-url', u)"
      />

      <!-- A failed turn, or a stderr line: named in plain words (TurnFailureCard). -->
      <TurnFailureCard
        v-else-if="entry.kind === 'error' || (entry.kind === 'result' && entry.is_error)"
        :entry="entry"
        :cut="failureRows.cutOf.get(i)"
      />
      <!-- A successful result only when it carries its own text: the final
           message is already its own entry, so a "Completed" box would be noise. -->
      <div v-else-if="entry.kind === 'result' && entry.text" class="mt-2 rounded-md border p-3 border-success/20 bg-success/5">
        <div
          v-file-links
          v-mermaid
          v-copy-code
          v-html="renderText(entry.text)"
          class="markdown-output text-sm leading-relaxed text-foreground"
          @click="onProseClick"
        />
      </div>

      <!-- diagnostic log line (codex tracing / sidecar notes) -->
      <div
        v-else-if="entry.kind === 'log'"
        class="flex items-start gap-2 text-2xs font-mono text-foreground/45 leading-relaxed"
      >
        <Info class="h-3 w-3 mt-0.75 shrink-0 opacity-50" />
        <span
          class="shrink-0 uppercase text-2xs font-semibold tracking-wide px-1 py-px rounded mt-px"
          :class="logBadgeClass(entry.level)"
        >{{ entry.level }}</span>
        <span class="whitespace-pre-wrap break-all">{{ entry.text }}</span>
      </div>

      <!-- the turn went on on the fallback model (AC-17) -->
      <div
        v-else-if="entry.kind === 'model-fallback'"
        class="my-1 flex items-start gap-2 text-xs text-warning"
      >
        <AlertTriangle class="h-3 w-3 mt-0.5 shrink-0" />
        <span>{{ t('streamLog.modelFallback', { fallback: entry.fallback, model: entry.model }) }}</span>
      </div>
      <!-- a turn that ended well, flagged only for auto-mode skips (FU-58) -->
      <AutoModeUncheckedNote v-if="entry.kind === 'result' && entry.auto_mode_unchecked?.length" :reasons="entry.auto_mode_unchecked" />
      </div><!-- /block rail -->

      <!-- Row of buttons ending a turn: under the question bubble (aligned with
           it, past the avatar), after the answer's last entry. The row reads its
           live state itself, so the memo only tracks where rows are. -->
      <div
        v-if="footers.has(i)"
        :class="footers.get(i)!.side === 'question' ? 'flex justify-end pr-9 -mt-1' : 'mt-1'"
      >
        <MsgActions
          :side="footers.get(i)!.side"
          :has-text="footers.get(i)!.hasText"
          :rewind-turn="footers.get(i)!.rewindTurn"
          :prompt-at="turnPromptAt(footers.get(i)!)"
          :times="footers.get(i)!"
          :state="msgActionsState"
          :run="(action, from) => runTurnAction(i, action, from)"
        />
      </div>
      </div><!-- /entry body -->
      </template>
      <!-- A turn ending on a tool call ends inside its block: keep its row of
           buttons in view while the block is folded. -->
      <div v-else-if="footers.has(i)" class="mt-1">
        <MsgActions
          :side="footers.get(i)!.side"
          :has-text="footers.get(i)!.hasText"
          :rewind-turn="footers.get(i)!.rewindTurn"
          :prompt-at="turnPromptAt(footers.get(i)!)"
          :times="footers.get(i)!"
          :state="msgActionsState"
          :run="(action, from) => runTurnAction(i, action, from)"
        />
      </div>
    </template>

    <!-- Running indicator -->
    <div
      v-if="running && !lastEntryIsResult"
      class="thinking-indicator flex items-center gap-2 text-xs font-mono"
    >
      <span class="thinking-icon inline-flex">
        <Sparkles class="h-3 w-3 text-emerald-400" />
      </span>
      <span v-if="liveStatusText" :class="liveStatus?.kind === 'retry' ? 'text-warning' : 'text-foreground/60'">{{ liveStatusText }}</span>
      <span v-else class="thinking-text">{{ t('streamLog.thinking') }}</span>
      <span class="thinking-dots" aria-hidden="true">
        <span class="thinking-dot"></span>
        <span class="thinking-dot"></span>
        <span class="thinking-dot"></span>
      </span>
    </div>

    <component
      :is="desktop.MessageFullscreen"
      v-if="turnActionsOn && desktop"
      :open="!!fullscreen"
      :title="fullscreen?.title ?? ''"
      :sources="fullscreen ? [fullscreen.text] : []"
      :owner="owner"
      :turn="!!fullscreen?.entries"
      @close="fullscreen = null"
    >
      <template v-if="fullscreen" #default="{ log }">
        <StreamLog
          v-if="fullscreen.entries"
          no-turn-actions
          v-bind="log"
          :entries="fullscreen.entries"
          :render-text="renderText"
          :file-matcher="fileMatcher"
          :file-exists="fileExists"
          :file-list-version="fileListVersion"
          :path-checker="pathChecker"
          :project-path="projectPath"
          :run-id="runId"
          @open-file="(path, line) => emit('open-file', path, line)"
          @open-url="(url) => emit('open-url', url)"
        />
        <div v-else-if="fullscreen.plain" class="min-w-0 whitespace-pre-wrap text-sm leading-relaxed text-foreground [overflow-wrap:anywhere]">{{ fullscreen.text }}</div>
        <div
          v-else
          v-file-links
          v-mermaid
          v-copy-code
          v-html="renderText(fullscreen.text)"
          class="markdown-output text-sm leading-relaxed text-foreground"
          @click="onProseClick"
          @contextmenu="onLinkContextMenu"
        />
      </template>
    </component>

    <component
      :is="desktop.FileLinkMenu"
      v-if="projectPath && desktop"
      :project-path="projectPath"
      :target="linkMenu"
      @open="(path: string, line: number | null) => emit('open-file', path, line)"
      @close="linkMenu = null"
    />
  </div>
</template>

<style scoped>
/* A turn's folded work hangs from a rail under its header. The log spaces its
   entries with `space-y-3` (a bottom margin); on the rail that gap becomes
   padding instead, so the line runs unbroken from one step to the next. */
.turn-activity-open {
  margin-block-end: 0.125rem;
}
.turn-step-wrap {
  margin-block-end: 0;
}
.turn-step {
  margin-left: 0.6rem;
  padding-left: 0.85rem;
  border-left: 1px solid hsl(var(--border));
}
.turn-step:not(.turn-step-last) {
  padding-block-end: 0.75rem;
}

/* Icon: gentle breathing glow + subtle rotation to feel "alive". */
.thinking-icon {
  animation: thinking-icon-pulse 1.8s ease-in-out infinite;
  transform-origin: center;
}

@keyframes thinking-icon-pulse {
  0%, 100% {
    opacity: 0.55;
    transform: scale(0.92) rotate(-6deg);
    filter: drop-shadow(0 0 0 rgba(52, 211, 153, 0));
  }
  50% {
    opacity: 1;
    transform: scale(1.08) rotate(6deg);
    filter: drop-shadow(0 0 4px rgba(52, 211, 153, 0.5));
  }
}

/* Text: animated shimmer sweeping across the word. */
.thinking-text {
  background: linear-gradient(
    100deg,
    rgba(148, 163, 184, 0.45) 30%,
    rgba(52, 211, 153, 0.95) 50%,
    rgba(148, 163, 184, 0.45) 70%
  );
  background-size: 220% 100%;
  -webkit-background-clip: text;
  background-clip: text;
  color: transparent;
  animation: thinking-shimmer 2s linear infinite;
}

@keyframes thinking-shimmer {
  0% { background-position: 180% 0; }
  100% { background-position: -80% 0; }
}

/* Trailing dots that bounce in sequence. */
.thinking-dots {
  display: inline-flex;
  align-items: flex-end;
  gap: 3px;
  margin-left: -2px;
  padding-bottom: 1px;
}

.thinking-dot {
  width: 3px;
  height: 3px;
  border-radius: 9999px;
  background-color: rgb(52, 211, 153);
  animation: thinking-bounce 1.4s ease-in-out infinite;
}

.thinking-dot:nth-child(2) {
  animation-delay: 0.2s;
}

.thinking-dot:nth-child(3) {
  animation-delay: 0.4s;
}

@keyframes thinking-bounce {
  0%, 80%, 100% {
    transform: translateY(0);
    opacity: 0.4;
  }
  40% {
    transform: translateY(-4px);
    opacity: 1;
  }
}

/* Respect reduced-motion preferences: keep it readable, drop the motion. */
@media (prefers-reduced-motion: reduce) {
  .thinking-icon,
  .thinking-text,
  .thinking-dot {
    animation: none;
  }
  .thinking-text {
    color: rgba(148, 163, 184, 0.7);
  }
}
</style>
