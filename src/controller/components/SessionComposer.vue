<script setup lang="ts">
/**
 * Controller composer (Phase 4 parity, ported from RunView regions ~2603-2827 +
 * supporting logic). Backend-agnostic: props in, events out. Parity scope is
 * DELIBERATELY limited to four features — engine/model selectors (+ draft
 * effort), permission mode, slash-command palette and `@`-mention/attachments;
 * context-meter, budget and a started run's effort are OUT of
 * scope.
 *
 * Tauri-free: attachments are read via the browser {@link FileReader} into
 * base64 (no Tauri fs); `@`-mention paths come from the `projectFiles` prop and
 * are inserted as backticked paths (mirroring the desktop's literal-path style).
 */
import { computed, nextTick, onMounted, onUnmounted, ref, useId, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  ChevronDown, Cpu, FileText, Maximize2, Minimize2, Paperclip, Play, Send, Square, X,
} from 'lucide-vue-next'
import { Button, AppSelect } from '@/components/ui'
import HeaderButton from './HeaderButton.vue'

const { t } = useI18n()
import type { CombinedOption, EffortLevel } from '@/lib/engineOptions'
import { parsePick, pickValue } from '@/lib/sessionSelection'
import { remotePermissionChoices } from '@/lib/remotePermissionModes'
import { isImeKey } from '@/lib/imeKey'
import { keepIndexInList } from '@/lib/listCursor'
import { composerListAria, listboxOptionId, pointerTracker, type PointerPoint } from '@/lib/composerListbox'
import { matchSlashCommands, pickSlashCommand, slashQueryAt } from '@/lib/slashPalette'
import { pasteFileName, type PasteAsFileSetting } from '@/lib/pasteAsFile'
import { focusIfLost } from '@/lib/focusReturn'
import { pasteChoice, pasteErrorKey, type PasteSaveResult } from '../pasteFile'
import { composerOwnedSlash, paletteKeyAction, paletteSlashNames, type OwnedSlashAction } from '../composerOwnedSlash'
import { announce, clearAnnouncement } from '@/lib/liveAnnounce'
import { accountPicker } from '../accounts'
import type { ClaudeAccountChoice } from '../protocol'
import type { CmdAttachment, SlashCommand } from '../protocol'
import { draftEffortChoices } from '../draftEffort'

/** One outbound turn assembled by the composer. */
export interface ComposerTurn {
  text: string
  mentions: string[]
  attachments: CmdAttachment[]
  /** Called by the transport owner only after the command was eligible and sent. */
  accept: () => void
}

const props = withDefaults(
  defineProps<{
    /** Slash commands to offer in the palette. */
    slashCommands?: SlashCommand[]
    /** Project file paths for `@`-mention autocomplete. */
    projectFiles?: string[]
    /** The session's grouped model menu, values `engine:model` (controller/sessionPicker.ts). */
    modelOptions?: CombinedOption[]
    /** Why the session cannot send as it is ('' = it can): no eligible model, or one gone. */
    selectionHint?: string
    /** Managed Claude accounts a run may be switched to. */
    claudeAccounts?: ClaudeAccountChoice[]
    /** The account the run currently executes with; `''` = global `~/.claude`. */
    claudeAccountId?: string
    /** The same for Codex; `''` = no pick (the default). */
    codexAccounts?: ClaudeAccountChoice[]
    codexAccountId?: string
    /** Engine selectors (empty = default). */
    engine?: string
    model?: string
    /** A draft's effort pick ('' = Default) and levels ([] = no select). */
    effort?: string
    draftEffortLevels?: EffortLevel[]
    permissionMode?: string
    /** The mode a run without a pick takes; '' = an older Host that does not say. */
    defaultPermissionMode?: string
    /** True while the bound run is executing (drives Send vs Run + Cancel). */
    running?: boolean
    /** True while a turn is being sent (disables the primary button). */
    sending?: boolean
    /** True when the connection isn't ready (disables everything). */
    disabled?: boolean
    /** The run on screen (null = a new session not started: pastes stay text). */
    runId?: string | null
    /** The project's "long paste as a file" setting (absent = default). */
    pasteSetting?: Partial<PasteAsFileSetting> | null
    /** Saves a long paste on the Host for `runId` and resolves with its path. */
    savePaste?: ((runId: string, text: string) => Promise<PasteSaveResult>) | null
  }>(),
  {
    slashCommands: () => [],
    projectFiles: () => [],
    modelOptions: () => [],
    selectionHint: '',
    claudeAccounts: () => [],
    claudeAccountId: '',
    codexAccounts: () => [],
    codexAccountId: '',
    engine: '',
    model: '',
    effort: '',
    draftEffortLevels: () => [],
    permissionMode: '',
    defaultPermissionMode: '',
    running: false,
    sending: false,
    disabled: false,
    runId: null,
    pasteSetting: null,
    savePaste: null,
  },
)

const emit = defineEmits<{
  send: [turn: ComposerTurn]
  cancel: []
  'update:engine': [value: string]
  'update:model': [value: string]
  'update:effort': [value: string]
  'update:permissionMode': [value: string]
  'update:claudeAccountId': [value: string]
  'update:codexAccountId': [value: string]
  /** Ask the parent to (re)fetch the project file list (opened a mention). */
  requestFiles: []
}>()

const MENTION_LIMIT = 50
const MAX_IMAGE_BYTES = 10 * 1024 * 1024

const text = ref('')
const composerEl = ref<HTMLTextAreaElement | null>(null)
const fileInputEl = ref<HTMLInputElement | null>(null)

// ── unified model picker ───────────────────────────────────────────────────
// One grouped list of the models this session may use, built by the parent
// from the Host's verified catalog: no Default row, the engine is implied by the
// pick, and a started session lists only its own engine.
const shownPick = computed(() => (props.engine === 'claude' || props.engine === 'codex') && props.model ? pickValue(props.engine, props.model) : '')
// A run with no pick of its own reports an empty mode: the select shows the
// default the Host resolves it to, marked ★. An older Host does not send that
// default, so the Default row stays then. The Host refuses a turn from here in
// Bypass permissions / Don't ask, so they are not offered, and a pick or default
// in one of them gets a hint instead.
const permissionChoices = computed(() =>
  remotePermissionChoices(t, props.permissionMode, props.defaultPermissionMode, t('controller.composer.modelDefault')),
)
const effortChoices = computed(() => draftEffortChoices(t, props.effort, props.draftEffortLevels))
// The engine the parent resolved (the pick's, the run's, else the defaults').
const selectedEngine = computed(() => props.engine || 'claude')

// ── run-settings popover ──────────────────────────────────────────────────
// One dropdown for engine / account / permission / model, mirroring the desktop
// run-settings menu. Three inline selects competed for width on a phone.
const settingsOpen = ref(false)
const settingsRoot = ref<HTMLElement | null>(null)

function onSettingsPointerDown(e: MouseEvent): void {
  if (!settingsOpen.value) return
  const target = e.target as HTMLElement | null
  if (!target) return
  if (settingsRoot.value?.contains(target)) return
  // The select's dropdown teleports outside our root, so clicking an option
  // would otherwise close the whole menu before the choice registers.
  if (target.closest('[data-app-select-dropdown]')) return
  settingsOpen.value = false
}
onMounted(() => document.addEventListener('mousedown', onSettingsPointerDown))
onUnmounted(() => document.removeEventListener('mousedown', onSettingsPointerDown))

/** The account select of the run's engine (Claude or Codex). */
const accountSelect = computed(() =>
  accountPicker(
    selectedEngine.value,
    { choices: props.claudeAccounts, id: props.claudeAccountId },
    { choices: props.codexAccounts, id: props.codexAccountId },
    t('controller.composer.globalClaudeAccount'),
  ),
)
function onAccountSelect(v: string): void {
  if (accountSelect.value.field === 'codex') emit('update:codexAccountId', v)
  else emit('update:claudeAccountId', v)
}

/** Trigger-button label: the engine, or the account when one is chosen — that is
 * the setting most likely to surprise you mid-conversation. */
const settingsBadge = computed(() => accountSelect.value.pickedLabel ?? selectedEngine.value)

// Picking a model drives the engine too: its engine goes first, then the model.
function onModelSelect(value: string): void {
  const pick = parsePick(value)
  if (!pick) return
  emit('update:engine', pick.engine)
  emit('update:model', pick.model)
}

// `/model` and `/effort` are not sent (composerOwnedSlash): a one-line notice;
// `/model` and a draft's `/effort` open this popover on their select.
const slashHint = ref('')
let slashHintTimer: ReturnType<typeof setTimeout> | null = null
let settingsBySlash = false
onUnmounted(() => {
  if (slashHintTimer) clearTimeout(slashHintTimer)
  clearAnnouncement(slashHint)
})

function runOwnedSlash(a: OwnedSlashAction): void {
  announce(slashHint, t(a.hintKey, { cmd: a.cmd }))
  if (slashHintTimer) clearTimeout(slashHintTimer)
  slashHintTimer = setTimeout(() => clearAnnouncement(slashHint), 8000)
  if (!a.openSettings) return
  // Open in a later task: a palette pick is a mousedown that bubbles on to
  // `document`, where onSettingsPointerDown would close a popover opened now.
  // A microtask still runs before that listener, and `.stop` on the row would
  // hide the event from every other `document` listener too.
  setTimeout(() => {
    settingsOpen.value = true
    settingsBySlash = true
    // AppSelect has no focus API; its trigger is the root's first button. Mid-turn
    // it is disabled, so focus stays in the composer.
    void nextTick(() => settingsRoot.value?.querySelector<HTMLButtonElement>(`[data-controller-run-settings="${a.focus ?? 'model'}"] > button`)?.focus())
  })
}
// Closing with focus inside unmounts the popover and drops focus to <body>.
watch(settingsOpen, (open) => {
  if (open || !settingsBySlash) return
  settingsBySlash = false
  focusIfLost(() => composerEl.value)
})

// ── attachments (base64 images) + file references ─────────────────────────
interface PendingImage {
  id: string
  mime: string
  data: string // base64 (no data-URL prefix)
  url: string // data URL for the thumbnail
}
interface PendingFile {
  id: string
  name: string
  path: string
  /** A long paste saved on the Host (RT-26): `path` is its Host path, sent as a
   * file reference instead of an embedded attachment. */
  hostPath?: boolean
}
const pendingImages = ref<PendingImage[]>([])
const pendingFiles = ref<PendingFile[]>([])
let imageSeq = 0
let fileSeq = 0

function pushPendingImage(mime: string, data: string): void {
  pendingImages.value.push({ id: `img-${imageSeq++}`, mime, data, url: `data:${mime};base64,${data}` })
}

function addImageFile(file: File | null): void {
  if (!file || !file.type.startsWith('image/')) return
  if (file.size > MAX_IMAGE_BYTES) {
    alert(t('controller.composer.imageTooLarge', { size: MAX_IMAGE_BYTES / 1024 / 1024 }))
    return
  }
  const reader = new FileReader()
  reader.onload = () => {
    const url = String(reader.result || '')
    const comma = url.indexOf(',')
    if (comma < 0) return
    pushPendingImage(file.type, url.slice(comma + 1))
  }
  reader.readAsDataURL(file)
}

function removePendingImage(id: string): void {
  pendingImages.value = pendingImages.value.filter((img) => img.id !== id)
}

// One picker for everything: images go to the thumbnail strip, other files are
// attached by name (embedded base64). The FileReader reads them the same way;
// the Host receives {name, mime, data_base64}.
const pendingFileData = new Map<string, CmdAttachment>()

function onPickFiles(e: Event): void {
  const inp = e.target as HTMLInputElement
  for (const f of Array.from(inp.files ?? [])) addAttachedFile(f)
  inp.value = ''
}

function addAttachedFile(file: File): void {
  if (file.type.startsWith('image/')) {
    addImageFile(file)
    return
  }
  if (file.size > MAX_IMAGE_BYTES) {
    alert(t('controller.composer.fileTooLarge', { size: MAX_IMAGE_BYTES / 1024 / 1024 }))
    return
  }
  const id = `file-${fileSeq++}`
  const reader = new FileReader()
  reader.onload = () => {
    const url = String(reader.result || '')
    const comma = url.indexOf(',')
    if (comma < 0) return
    pendingFileData.set(id, {
      name: file.name,
      mime: file.type || 'application/octet-stream',
      data_base64: url.slice(comma + 1),
    })
    pendingFiles.value.push({ id, name: file.name, path: file.name })
  }
  reader.readAsDataURL(file)
}

function removePendingFile(id: string): void {
  pendingFiles.value = pendingFiles.value.filter((f) => f.id !== id)
  pendingFileData.delete(id)
}

function onComposerPaste(e: ClipboardEvent): void {
  const items = e.clipboardData?.items
  if (!items) return
  let handled = false
  for (const item of items) {
    if (item.kind === 'file' && item.type.startsWith('image/')) {
      const file = item.getAsFile()
      if (file) {
        addImageFile(file)
        handled = true
      }
    }
  }
  if (handled) {
    e.preventDefault()
    return
  }
  pasteLongText(e)
}

// ── long paste as a file (RT-26) ──────────────────────────────────────────
// A text paste over the project's threshold, in a run that exists, is saved on
// the Host and attached by path, like the desktop. Failure puts the text into
// the draft where the paste would have gone, with a short error.
const pasteSaving = ref(0)
const pasteError = ref('')
let pasteErrorTimer: ReturnType<typeof setTimeout> | null = null

function showPasteError(msg: string): void {
  announce(pasteError, msg)
  if (pasteErrorTimer) clearTimeout(pasteErrorTimer)
  pasteErrorTimer = setTimeout(() => clearAnnouncement(pasteError), 8000)
}
onUnmounted(() => {
  if (pasteErrorTimer) clearTimeout(pasteErrorTimer)
  clearAnnouncement(pasteError)
})

function pasteLongText(e: ClipboardEvent): void {
  const runId = props.runId ?? null
  const save = props.savePaste
  const pasted = e.clipboardData?.getData('text/plain') ?? ''
  if (!save || pasteChoice({ hasImage: false, runId, text: pasted, setting: props.pasteSetting }) !== 'file') return
  e.preventDefault()
  const el = composerEl.value
  const start = el?.selectionStart ?? text.value.length
  const end = el?.selectionEnd ?? start
  pasteSaving.value++
  void save(runId!, pasted)
    .then((r) => {
      if (r.ok) {
        const id = `file-${fileSeq++}`
        pendingFiles.value.push({ id, name: pasteFileName(r.path), path: r.path, hostPath: true })
        return
      }
      const key = pasteErrorKey(r.reason)
      showPasteError(t(`controller.composer.${key}`, { reason: r.reason }))
      // The draft may have changed meanwhile: clamp the remembered selection.
      const len = text.value.length
      const a = Math.min(start, len)
      const b = Math.min(Math.max(end, a), len)
      text.value = text.value.slice(0, a) + pasted + text.value.slice(b)
      nextTick(() => {
        const pos = a + pasted.length
        el?.setSelectionRange(pos, pos)
      })
    })
    .finally(() => pasteSaving.value--)
}

// ── auto-resize / expand ───────────────────────────────────────────────────
const composerExpanded = ref(false)

function autoResize(): void {
  const el = composerEl.value
  if (!el) return
  if (composerExpanded.value) {
    el.style.height = `${Math.round(window.innerHeight * 0.5)}px`
    el.style.overflowY = 'auto'
    return
  }
  const maxPx = 180
  el.style.height = 'auto'
  const next = Math.min(el.scrollHeight, maxPx)
  el.style.height = `${next}px`
  el.style.overflowY = el.scrollHeight > maxPx ? 'auto' : 'hidden'
}

function toggleExpand(): void {
  composerExpanded.value = !composerExpanded.value
  nextTick(() => {
    autoResize()
    composerEl.value?.focus()
  })
}

watch(text, () => autoResize(), { flush: 'post' })

/** The suggested next prompt (FX-20): onto its own line at the end of the
 * draft to edit first, like the desktop chip. Never sent from here. */
function useSuggestion(suggestion: string): void {
  const sep = text.value && !text.value.endsWith('\n') ? '\n' : ''
  text.value = `${text.value}${sep}${suggestion}`
  nextTick(() => {
    const el = composerEl.value
    if (!el) return
    el.focus()
    el.setSelectionRange(text.value.length, text.value.length)
  })
}
defineExpose({ useSuggestion })

// ── slash-command palette ──────────────────────────────────────────────────
const slashOpen = ref(false)
const slashQuery = ref('')
const slashIndex = ref(0)
const slashNames = computed(() => paletteSlashNames(props.slashCommands.map((c) => c.name), props.engine))
const slashItems = computed(() => matchSlashCommands(slashNames.value, slashQuery.value))

// The element's value and caret, not `text`: an IME defers the v-model update.
function textAndCaret(): { value: string; caret: number } {
  const el = composerEl.value
  const value = el?.value ?? text.value
  return { value, caret: el?.selectionStart ?? value.length }
}

function detectSlash(): void {
  const { value, caret } = textAndCaret()
  const q = slashQueryAt(value, caret)
  if (q === null || !slashNames.value.length) {
    slashOpen.value = false
    return
  }
  slashQuery.value = q
  slashIndex.value = 0
  slashOpen.value = true
}

function selectSlash(name: string): void {
  const { value, caret } = textAndCaret()
  const next = pickSlashCommand(value, caret, slashQuery.value, name)
  slashOpen.value = false
  // `model` / `effort` act at once and insert nothing; like the desktop, only the
  // command token goes, and a stale pick still acts.
  const owned = composerOwnedSlash(`/${name}`, props.running, props.engine, !!effortChoices.value)
  if (owned) {
    if (next) text.value = value.slice(caret).trimStart()
    runOwnedSlash(owned)
    return
  }
  if (!next) return
  text.value = next.text
  nextTick(() => {
    const el = composerEl.value
    if (el) {
      el.focus()
      el.setSelectionRange(next.caret, next.caret)
    }
  })
}

// The palette shows about nine of up to ~100 rows: keep the keyboard row in
// view, also when ↑ wraps from the first row to the last.
const slashListEl = ref<HTMLElement | null>(null)
watch(slashIndex, async (i) => {
  await nextTick()
  slashListEl.value?.querySelector<HTMLElement>(`[data-slash-row="${i}"]`)?.scrollIntoView({ block: 'nearest' })
})

// ── @-mention autocomplete ─────────────────────────────────────────────────
const mentionOpen = ref(false)
const mentionQuery = ref('')
const mentionStart = ref(0)
const mentionIndex = ref(0)

function scoreMention(path: string, q: string): number {
  const lp = path.toLowerCase()
  const slash = lp.lastIndexOf('/')
  const base = slash >= 0 ? lp.slice(slash + 1) : lp
  if (base === q) return 1000
  if (base.startsWith(q)) return 900 - base.length
  const bi = base.indexOf(q)
  if (bi >= 0) return 700 - bi - base.length * 0.01
  const pi = lp.indexOf(q)
  if (pi >= 0) return 500 - pi - lp.length * 0.01
  let qi = 0
  for (let i = 0; i < lp.length && qi < q.length; i++) {
    if (lp[i] === q[qi]) qi++
  }
  if (qi === q.length) return 200 - lp.length * 0.01
  return -1
}

const mentionItems = computed<string[]>(() => {
  const q = mentionQuery.value.toLowerCase()
  const src = props.projectFiles
  if (!q) return src.slice(0, MENTION_LIMIT)
  const scored: Array<{ p: string; s: number }> = []
  for (const p of src) {
    const s = scoreMention(p, q)
    if (s >= 0) scored.push({ p, s })
  }
  scored.sort((a, b) => b.s - a.s)
  return scored.slice(0, MENTION_LIMIT).map((x) => x.p)
})
// The file list can shrink while the popup stays open (a refetch); keep the
// highlighted row on a real item.
watch(() => mentionItems.value.length, (n) => { mentionIndex.value = keepIndexInList(mentionIndex.value, n) })
// The list shows up to MENTION_LIMIT files in a box as tall as the palette's:
// keep its keyboard row in view too.
const mentionListEl = ref<HTMLElement | null>(null)
watch(mentionIndex, async (i) => {
  await nextTick()
  mentionListEl.value?.querySelector<HTMLElement>(`[data-mention-row="${i}"]`)?.scrollIntoView({ block: 'nearest' })
})

function detectMention(): void {
  const el = composerEl.value
  if (!el) {
    mentionOpen.value = false
    return
  }
  const caret = el.selectionStart ?? 0
  const t = el.value
  let i = caret - 1
  while (i >= 0) {
    const ch = t[i]
    if (ch === '@') break
    if (ch === ' ' || ch === '\n' || ch === '\t') {
      mentionOpen.value = false
      return
    }
    i--
  }
  if (i < 0 || t[i] !== '@') {
    mentionOpen.value = false
    return
  }
  const prev = i > 0 ? t[i - 1] : ''
  if (prev && !/\s/.test(prev)) {
    mentionOpen.value = false
    return
  }
  const wasOpen = mentionOpen.value
  mentionStart.value = i
  mentionQuery.value = t.slice(i + 1, caret)
  mentionIndex.value = 0
  mentionOpen.value = true
  // Ask the parent to (re)fetch files when a mention session first opens.
  if (!wasOpen) emit('requestFiles')
}

function selectMention(path: string | undefined): void {
  if (!path) return
  const el = composerEl.value
  const caret = el?.selectionStart ?? text.value.length
  const before = text.value.slice(0, mentionStart.value)
  const after = text.value.slice(caret)
  const insert = `\`${path}\` `
  text.value = before + insert + after
  mentionOpen.value = false
  nextTick(() => {
    const pos = before.length + insert.length
    if (el) {
      el.focus()
      el.setSelectionRange(pos, pos)
    }
  })
}

function onInput(): void {
  detectMention()
  detectSlash()
}

// ── list semantics for screen readers, and the pointer ─────────────────────
// Focus stays in the textarea, so it points screen readers at the open list's highlighted row.
const slashListId = useId()
const mentionListId = useId()
const listAria = computed(() => composerListAria(
  { id: slashListId, open: slashOpen.value, count: slashItems.value.length, index: slashIndex.value },
  { id: mentionListId, open: mentionOpen.value, count: mentionItems.value.length, index: mentionIndex.value },
))
// A list scrolling under a still pointer gets a mousemove too (the engines' fake
// move, at the last pointer position): only a real move takes the highlight
// from the keyboard row. Every move is recorded, also where the pointer rests
// off the rows (padding, outside). The window listener is bubble phase, so a
// row's handler (target phase) compares before the window records the move.
const pointer = pointerTracker()
const pointerAt = (e: MouseEvent): PointerPoint => ({ x: e.clientX, y: e.clientY })
function pointerMovedOn(e: MouseEvent): boolean {
  return pointer.moved(pointerAt(e))
}
function recordPointer(e: MouseEvent) {
  pointer.record(pointerAt(e))
}
onMounted(() => window.addEventListener('mousemove', recordPointer, { passive: true }))
onUnmounted(() => window.removeEventListener('mousemove', recordPointer))
function hoverSlash(e: MouseEvent, i: number) {
  if (pointerMovedOn(e)) slashIndex.value = i
}
function hoverMention(e: MouseEvent, i: number) {
  if (pointerMovedOn(e)) mentionIndex.value = i
}

// ── primary action / labels ────────────────────────────────────────────────
const hasContent = computed(
  () => text.value.trim().length > 0 || pendingImages.value.length > 0 || pendingFiles.value.length > 0,
)

const sendKind = computed<'sending' | 'send' | 'run'>(() => {
  if (props.sending) return 'sending'
  if (props.running) return 'send'
  return 'run'
})

const sendLabel = computed(() => {
  switch (sendKind.value) {
    case 'sending':
      return t('controller.composer.sending')
    case 'send':
      return t('controller.composer.send')
    default:
      return t('controller.composer.run')
  }
})

const primaryDisabled = computed(() => {
  // A paste still being saved would miss this turn.
  if (props.disabled || props.sending || pasteSaving.value > 0 || props.selectionHint) return true
  // A "Run" with no content still triggers the default prompt on the host.
  if (!props.running) return false
  return !hasContent.value
})

const placeholder = computed(() =>
  props.running
    ? t('controller.composer.placeholderRunning')
    : t('controller.composer.placeholderIdle'),
)

function collectMentions(): string[] {
  // Extract backticked paths that match a known project file.
  const known = new Set(props.projectFiles)
  const out: string[] = []
  const re = /`([^`]+)`/g
  let m: RegExpExecArray | null
  while ((m = re.exec(text.value))) {
    const p = m[1].trim().replace(/\/$/, '')
    if (known.has(p) && !out.includes(p)) out.push(p)
  }
  return out
}

function submit(): void {
  // Before the send guards: nothing is sent, and `/model` is the way to the model
  // select when a selection hint blocks sending. Attachments stay for the next turn;
  // a command Codex lacks keeps its text too, like the desktop.
  const owned = composerOwnedSlash(text.value, props.running, props.engine, !!effortChoices.value)
  if (owned) {
    if (!owned.keepDraft) text.value = ''
    runOwnedSlash(owned)
    return
  }
  if (primaryDisabled.value) return
  const attachments: CmdAttachment[] = [
    ...pendingImages.value.map((img) => ({ name: `${img.id}`, mime: img.mime, data_base64: img.data })),
    ...pendingFiles.value.map((f) => pendingFileData.get(f.id)).filter((a): a is CmdAttachment => !!a),
  ]
  const mentions = collectMentions()
  for (const f of pendingFiles.value) if (f.hostPath && !mentions.includes(f.path)) mentions.push(f.path)
  let accepted = false
  const accept = (): void => {
    if (accepted) return
    accepted = true
    text.value = ''
    pendingImages.value = []
    pendingFiles.value = []
    pendingFileData.clear()
    clearAnnouncement(pasteError)
    clearAnnouncement(slashHint)
    mentionOpen.value = false
    slashOpen.value = false
    nextTick(autoResize)
  }
  // Keep the draft and attachments until the connection confirms this command
  // was eligible for the authenticated ACTIVE channel and WebSocket.send did
  // not fail synchronously.
  emit('send', { text: text.value.trim(), mentions, attachments, accept })
}

function onKeydown(e: KeyboardEvent): void {
  if (isImeKey(e)) return // let the input method confirm its text
  if (slashOpen.value && slashItems.value.length) {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      slashIndex.value = (slashIndex.value + 1) % slashItems.value.length
      return
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault()
      slashIndex.value = (slashIndex.value - 1 + slashItems.value.length) % slashItems.value.length
      return
    }
    if (e.key === 'Enter' || e.key === 'Tab') {
      // A typed `/model` / `/effort` beats another highlighted row: Tab only
      // closes, Enter falls to the send branch below (Shift+Enter keeps its newline).
      const act = paletteKeyAction(e.key, textAndCaret().value, slashItems.value[slashIndex.value])
      if (act === 'pick') {
        e.preventDefault()
        selectSlash(slashItems.value[slashIndex.value])
        return
      }
      slashOpen.value = false
      if (act === 'close') {
        e.preventDefault()
        return
      }
    }
    if (e.key === 'Escape') {
      e.preventDefault()
      slashOpen.value = false
      return
    }
  }
  if (mentionOpen.value && mentionItems.value.length) {
    if (e.key === 'ArrowDown') {
      e.preventDefault()
      mentionIndex.value = (mentionIndex.value + 1) % mentionItems.value.length
      return
    }
    if (e.key === 'ArrowUp') {
      e.preventDefault()
      mentionIndex.value = (mentionIndex.value - 1 + mentionItems.value.length) % mentionItems.value.length
      return
    }
    if (e.key === 'Enter' || e.key === 'Tab') {
      e.preventDefault()
      selectMention(mentionItems.value[mentionIndex.value])
      return
    }
    if (e.key === 'Escape') {
      e.preventDefault()
      mentionOpen.value = false
      return
    }
  }
  if (e.key === 'Enter' && !e.shiftKey) {
    e.preventDefault()
    if (e.repeat) return // a held Enter sends once
    submit()
  }
}
</script>

<template>
  <div class="border-t border-border bg-card/40 px-3 py-2 shrink-0">
    <div class="relative">
      <!-- Slash-command palette -->
      <div
        v-if="slashOpen && slashItems.length"
        ref="slashListEl"
        class="absolute bottom-full left-0 mb-1 max-h-60 w-72 max-w-[80vw] overflow-y-auto rounded-md border border-popover-border bg-popover shadow-lg z-20"
      >
        <ul :id="slashListId" role="listbox" :aria-label="t('run.slashListLabel')" class="py-1 text-xs">
          <li
            v-for="(cmd, i) in slashItems"
            :id="listboxOptionId(slashListId, i)"
            :key="cmd"
            role="option"
            tabindex="-1"
            :aria-selected="i === slashIndex"
            :data-slash-row="i"
            class="flex items-center gap-2 px-3 py-1.5 cursor-pointer font-mono"
            :class="i === slashIndex ? 'bg-primary/15 text-foreground' : 'text-foreground/80 hover:bg-muted'"
            @mousedown.prevent.left.exact="selectSlash(cmd)"
            @mousemove="hoverSlash($event, i)"
          >
            <span class="text-primary">/</span>
            <span class="truncate">{{ cmd }}</span>
          </li>
        </ul>
      </div>

      <!-- @-mention autocomplete -->
      <div
        v-if="mentionOpen && mentionItems.length"
        ref="mentionListEl"
        class="absolute bottom-full left-0 mb-1 max-h-60 w-[28rem] max-w-[80vw] overflow-y-auto rounded-md border border-popover-border bg-popover shadow-lg z-20"
      >
        <ul :id="mentionListId" role="listbox" :aria-label="t('run.mentionListLabel')" class="py-1 text-xs">
          <li
            v-for="(item, i) in mentionItems"
            :id="listboxOptionId(mentionListId, i)"
            :key="item"
            role="option"
            tabindex="-1"
            :aria-selected="i === mentionIndex"
            :data-mention-row="i"
            class="flex items-center gap-2 px-3 py-1.5 cursor-pointer font-mono"
            :class="i === mentionIndex ? 'bg-primary/15 text-foreground' : 'text-foreground/80 hover:bg-muted'"
            @mousedown.prevent.left.exact="selectMention(item)"
            @mousemove="hoverMention($event, i)"
          >
            <FileText class="h-3.5 w-3.5 shrink-0 opacity-60" />
            <span class="truncate">{{ item }}</span>
          </li>
        </ul>
      </div>

      <!-- Image thumbnails -->
      <div v-if="pendingImages.length" class="flex flex-wrap gap-2 mb-2">
        <div
          v-for="img in pendingImages"
          :key="img.id"
          class="relative h-16 w-16 rounded-md border border-border overflow-hidden group"
        >
          <img :src="img.url" class="h-full w-full object-cover" :alt="t('controller.composer.attachedImage')" />
          <button
            class="absolute top-0.5 right-0.5 h-6 w-6 rounded-full bg-background/80 border border-border flex items-center justify-center text-foreground/70 hover:text-foreground hover:bg-background cursor-pointer opacity-0 group-hover:opacity-100 focus-visible:opacity-100 pointer-coarse:opacity-100 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring transition-opacity"
            :title="t('controller.composer.removeImage')"
            :aria-label="t('controller.composer.removeImage')"
            @click="removePendingImage(img.id)"
          >
            <X class="h-3 w-3" />
          </button>
        </div>
      </div>

      <!-- File chips -->
      <div v-if="pendingFiles.length" class="flex flex-wrap gap-1.5 mb-2">
        <div
          v-for="file in pendingFiles"
          :key="file.id"
          class="group flex items-center gap-1.5 h-7 pl-2 pr-1 rounded-md border border-border bg-muted/40 text-xs max-w-64"
          :title="file.hostPath ? file.path : file.name"
        >
          <FileText class="h-3.5 w-3.5 shrink-0 opacity-60" />
          <span class="truncate font-mono">{{ file.name }}</span>
          <button
            class="relative h-4 w-4 rounded-full flex items-center justify-center text-muted-foreground hover:text-foreground hover:bg-background cursor-pointer shrink-0 before:absolute before:-inset-2 before:content-['']"
            :title="t('controller.composer.removeFile')"
            :aria-label="t('controller.composer.removeFile')"
            @click="removePendingFile(file.id)"
          >
            <X class="h-2.5 w-2.5" />
          </button>
        </div>
      </div>

      <!-- Live regions stay mounted (only their text changes) so a screen reader announces it;
           empty = sr-only, no space. -->
      <!-- Long paste being saved on the Host / why it could not be -->
      <p :class="pasteSaving ? 'mb-2 text-2xs text-muted-foreground' : 'sr-only'" role="status">
        {{ pasteSaving ? t('controller.composer.pasteSaving') : '' }}
      </p>
      <p :class="pasteError ? 'mb-2 text-2xs text-destructive' : 'sr-only'" role="alert">{{ pasteError }}</p>
      <!-- The popover opens upward over this line and shows the notice itself: hidden by class, never
           unmounted, so it stays the one live region and is announced once. -->
      <p :class="slashHint && !settingsOpen ? 'mb-2 text-2xs text-info' : 'sr-only'" role="status" data-slash-hint>{{ slashHint }}</p>
      <p :class="selectionHint ? 'mb-2 text-2xs text-warning' : 'sr-only'" role="status" data-selection-hint>{{ selectionHint }}</p>

      <input ref="fileInputEl" type="file" multiple class="hidden" aria-hidden="true" tabindex="-1" @change="onPickFiles" />

      <!-- Prompt card -->
      <div class="relative rounded-lg border border-border bg-background focus-within:ring-1 focus-within:ring-ring transition-colors">
        <textarea
          ref="composerEl"
          v-model="text"
          rows="2"
          :placeholder="placeholder"
          :aria-label="placeholder"
          :aria-controls="listAria.controls"
          :aria-activedescendant="listAria.activeDescendant"
          class="w-full resize-none px-3 pt-2.5 pb-1 bg-transparent text-xs focus:outline-none font-mono min-h-[2.75rem] leading-relaxed"
          :disabled="disabled || sending"
          @keydown="onKeydown"
          @input="onInput"
          @click="onInput"
          @compositionend="onInput"
          @paste="onComposerPaste"
          @blur="mentionOpen = false; slashOpen = false"
        />

        <!-- Footer toolbar — two rows so nothing overflows on a phone: the
             selectors share the width (flex-1 + min-w-0), actions sit below. -->
        <div class="px-1.5 pb-1.5 space-y-1.5">
          <!-- Action row: attachments/expand on the left, Send/Cancel on the right. -->
          <div class="flex items-center gap-1.5">
            <HeaderButton
              :disabled="disabled || sending"
              :label="t('controller.composer.attachFile')"
              @click="fileInputEl?.click()"
            >
              <Paperclip class="h-4 w-4" />
            </HeaderButton>
            <HeaderButton
              :label="composerExpanded ? t('controller.composer.collapseComposer') : t('controller.composer.expandComposer')"
              @click="toggleExpand"
            >
              <component :is="composerExpanded ? Minimize2 : Maximize2" class="h-4 w-4" />
            </HeaderButton>

            <!-- One dropdown for every run setting, mirroring the desktop
                 run-settings menu. Three separate selects fought for width on a
                 phone and pushed the send button around. The wrapper is no
                 control (role none): it only catches Esc from the trigger and the dialog. -->
            <div ref="settingsRoot" role="none" class="relative shrink-0" @keydown.esc.stop="settingsOpen = false">
              <button
                class="inline-flex items-center gap-1 h-8 px-2 rounded-md text-foreground/70 hover:text-foreground hover:bg-accent transition-colors cursor-pointer"
                :title="t('controller.composer.runSettings')"
                :aria-label="t('controller.composer.runSettings')"
                aria-haspopup="dialog"
                :aria-expanded="settingsOpen"
                @click.stop="settingsOpen = !settingsOpen"
              >
                <Cpu class="h-3.5 w-3.5 shrink-0" />
                <span class="text-2xs font-medium max-w-20 truncate">{{ settingsBadge }}</span>
                <ChevronDown
                  class="h-3 w-3 shrink-0 text-muted-foreground transition-transform duration-200"
                  :class="{ 'rotate-180': settingsOpen }"
                />
              </button>
              <div
                v-if="settingsOpen"
                role="dialog"
                class="absolute bottom-full left-0 z-30 mb-2 w-64 max-w-[calc(100vw-2rem)] rounded-md border border-popover-border bg-popover p-3 shadow-lg shadow-black/20 space-y-3"
                :aria-label="t('controller.composer.runSettings')"
              >
                <!-- Visual copy only: the composer line stays mounted as the live region. -->
                <p v-if="slashHint" class="text-2xs text-info" aria-hidden="true" data-slash-hint>{{ slashHint }}</p>
                <div class="space-y-1.5">
                  <p class="text-2xs font-medium uppercase tracking-wider text-muted-foreground">
                    {{ t('controller.composer.modelSetting') }}
                  </p>
                  <AppSelect
                    :model-value="shownPick"
                    size="sm"
                    data-controller-run-settings="model"
                    :options="modelOptions"
                    :disabled="running"
                    class="h-8 w-full"
                    :title="t('controller.composer.modelTitle')"
                    @update:model-value="onModelSelect"
                  />
                </div>
                <div v-if="effortChoices" class="space-y-1.5">
                  <p class="text-2xs font-medium uppercase tracking-wider text-muted-foreground">
                    {{ t('settings.ai.defaultEffort') }}
                  </p>
                  <AppSelect
                    :model-value="effortChoices.shown"
                    size="sm"
                    data-controller-run-settings="effort"
                    :options="effortChoices.options"
                    :aria-label="effortChoices.ariaLabel"
                    class="w-full"
                    @update:model-value="emit('update:effort', $event)"
                  />
                </div>

                <!-- Only when the Host manages accounts for this engine. -->
                <div v-if="accountSelect.field" class="space-y-1.5">
                  <p class="text-2xs font-medium uppercase tracking-wider text-muted-foreground">
                    {{
                      t(
                        accountSelect.field === 'codex'
                          ? 'controller.composer.codexAccountSetting'
                          : 'controller.composer.claudeAccountSetting',
                      )
                    }}
                  </p>
                  <AppSelect
                    :model-value="accountSelect.shownId"
                    size="sm"
                    :options="accountSelect.options"
                    :disabled="running"
                    :title="running ? t('controller.composer.settingsLockedRunning') : ''"
                    class="h-8 w-full"
                    @update:model-value="onAccountSelect"
                  />
                </div>

                <div class="space-y-1.5">
                  <p class="text-2xs font-medium uppercase tracking-wider text-muted-foreground">
                    {{ t('controller.composer.permissionSetting') }}
                  </p>
                  <AppSelect
                    :model-value="permissionChoices.shown"
                    size="sm"
                    :options="permissionChoices.options"
                    :disabled="running"
                    class="h-8 w-full"
                    :title="t('controller.composer.permTitle')"
                    @update:model-value="emit('update:permissionMode', $event)"
                  />
                  <p v-if="permissionChoices.blocked" class="text-2xs text-warning">{{ t('controller.composer.permDesktopOnly') }}</p>
                </div>
              </div>
            </div>

            <div class="ml-auto flex items-center gap-1.5 shrink-0">
              <Button
                v-if="running"
                variant="destructive"
                class="shrink-0"
                :title="t('controller.composer.cancelTitle')"
                @click="emit('cancel')"
              >
                <Square class="h-3.5 w-3.5" fill="currentColor" />
                {{ t('controller.composer.cancel') }}
              </Button>
              <Button
                v-if="!running"
                class="px-3.5 shrink-0"
                :disabled="primaryDisabled"
                @click="submit"
              >
                <component :is="sendKind === 'run' ? Play : Send" class="h-3.5 w-3.5" />
                {{ sendLabel }}
              </Button>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>
