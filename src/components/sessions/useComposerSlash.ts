// The composer's slash-command palette: the session's command list, the query
// at the caret, and inserting a picked command in front of the prompt.
// Matching rules live in lib/slashPalette (shared with the Controller web);
// the Global / plugin badges come from lib/slashScopes over `library_scan`.
// Split out of useRunComposer.
import { ref, computed, nextTick, shallowReactive, shallowRef, watch, type ComputedRef, type Ref } from 'vue'
import type { StreamEntry } from '@/lib/streamEvents'
import { invoke } from '@/lib/tauri'
import { CMD_LIBRARY_SCAN, type DiskItem } from '@/lib/libraryDisk'
import { matchSlashCommands, pickSlashCommand, slashQueryAt } from '@/lib/slashPalette'
import { mergeDiskSlashNames, slashRows as toSlashRows, slashScopeIndex } from '@/lib/slashScopes'
import { visibleSlashCommands } from '@/lib/cliSlashHidden'
import { CMD_REFRESH_CODEX_SLASH, draftCodexSlashMeta, metaSlashRows, withSideChatMeta } from '@/lib/codexSlash'
import { puppeteerOwnedSlash, typedOwnedSlashWins, withSideChatSlash, type OwnedSlash } from '@/lib/slashCommand'
import type { RunSessionCore } from './useRunSessionCore'

// Project ids are UUIDs, so this key never clashes with one.
const GLOBAL_KEY = '~global'
// Last good scan per scope, shared by every composer (split view included):
// a reopened palette shows its badges at once while the refresh runs behind.
const scanCache = shallowReactive(new Map<string, DiskItem[]>())
// One scan at a time across composers; an open during a scan is skipped, the next open refreshes.
let scanInFlight = false

// Disk changes (a skill added or renamed) show up the next time the palette opens,
// and when a session without a CLI list mounts (its list is topped up from the scan).
// A failed scan keeps the last good result; the palette works without badges.
async function refreshSlashScope(projectId: string | undefined): Promise<void> {
  if (scanInFlight) return
  scanInFlight = true
  try {
    const [global, project] = await Promise.allSettled([
      invoke<DiskItem[]>(CMD_LIBRARY_SCAN, { scope: 'global' }),
      projectId
        ? invoke<DiskItem[]>(CMD_LIBRARY_SCAN, { scope: 'project', projectId })
        : Promise.resolve<DiskItem[]>([]),
    ])
    if (global.status === 'fulfilled') scanCache.set(GLOBAL_KEY, global.value)
    else console.warn('[slashScope] global scan failed', projectId, global.reason)
    if (projectId) {
      if (project.status === 'fulfilled') scanCache.set(projectId, project.value)
      else console.warn('[slashScope] project scan failed', projectId, project.reason)
    }
  } finally {
    scanInFlight = false
  }
}

export interface ComposerSlashDeps {
  composerEl: Ref<HTMLTextAreaElement | null>
  followUpInput: Ref<string>
  historyEntries: Ref<StreamEntry[]>
  /** Open the model picker for a picked `model` or `effort` (useRunSettingsSlash); false: not yet (loading). */
  openForSlash: (cmd: OwnedSlash) => boolean
  editingMessage: ComputedRef<unknown>
}

export function useComposerSlash(core: RunSessionCore, deps: ComposerSlashDeps) {
  const { t, live, session, project, effectiveEngine, selection, isSessionWindow } = core
  const { composerEl, followUpInput, historyEntries, openForSlash, editingMessage } = deps

  // Claude advertises commands on system.init. Prefer the live session's list;
  // when viewing a finished run from disk the live session is gone, so fall back
  // to the commands captured in the history.
  const cliSlashCommands = computed((): string[] | null => {
    const liveCmds = session.value?.slashCommands
    if (liveCmds && liveCmds.length) return liveCmds
    for (let i = historyEntries.value.length - 1; i >= 0; i--) {
      const e = historyEntries.value[i]
      if (e.kind === 'system' && e.slashCommands?.length) return e.slashCommands
    }
    return null
  })
  // Brand-new session (no init event yet): the last commands this engine advertised
  // in any prior session, topped up with the skills and commands now on disk.
  // Claude's terminal-only built-ins drop out here, before detectSlash and the matcher read the
  // list; the user's own skill of the same name stays (lib/cliSlashHidden).
  // `/btw` (the side chat) is Puppeteer's own, on both engines; not listed in a pop-out.
  const slashCommands = computed(() => withSideChatSlash(visibleSlashCommands(
    cliSlashCommands.value ?? mergeDiskSlashNames(
      live.cachedSlashCommands(effectiveEngine.value),
      scanCache.get(GLOBAL_KEY) ?? [],
      project.value ? scanCache.get(project.value.id) ?? [] : [],
      effectiveEngine.value,
    ),
    effectiveEngine.value,
    slashScope.value,
  ), isSessionWindow))
  // Codex: the sources of the list (skills, plugins, prompts), from the same place as slashCommands.
  const slashMeta = computed(() => {
    if (session.value?.slashCommands.length) return session.value.slashMeta
    for (let i = historyEntries.value.length - 1; i >= 0; i--) {
      const e = historyEntries.value[i]
      if (e.kind === 'system' && e.slashCommands?.length) return e.slashMeta
    }
    return undefined
  })
  const draftMeta = shallowRef<ReturnType<typeof draftCodexSlashMeta> | undefined>()
  const draftAccount = computed(() => {
    const pick = selection.value
    return pick?.engine === 'codex' && !pick.locked ? pick.accountId : null
  })
  const slashOpen = ref(false)
  watch([slashOpen, draftAccount], async ([open, id], _, onCleanup) => {
    draftMeta.value = undefined
    if (!open || !id) return
    let stale = false
    onCleanup(() => { stale = true })
    try {
      const global = await invoke<DiskItem[]>(CMD_LIBRARY_SCAN, { scope: 'global', engine: 'codex', codexAccountId: id })
      if (!stale) draftMeta.value = draftCodexSlashMeta(global)
    } catch (e) {
      if (!stale) console.warn('[slash] Codex Global scan failed', e)
    }
  })
  const slashQuery = ref('')
  const slashIndex = ref(0)
  const metaRows = computed(() => {
    const meta = slashMeta.value ?? (draftAccount.value ? (draftMeta.value ?? draftCodexSlashMeta([])) : undefined)
    return meta ? metaSlashRows(withSideChatMeta(meta, isSessionWindow), slashQuery.value) : null
  })
  // One item per row, so the keyboard pick (slashItems[slashIndex]) stays on the highlighted row.
  const slashItems = computed(() => metaRows.value?.map((r) => r.name) ?? matchSlashCommands(slashCommands.value, slashQuery.value))

  // Read straight from the DOM element rather than the v-model ref: while an IME
  // (e.g. Vietnamese Telex) is composing, Vue defers updating `followUpInput`
  // until `compositionend`, so the ref is stale on every `input` event. The
  // element's own `.value` and caret are always current. Fall back to the ref
  // (caret at the end) pre-mount.
  function textAndCaret(): { text: string; caret: number } {
    const el = composerEl.value
    const text = el?.value ?? followUpInput.value
    return { text, caret: el?.selectionStart ?? text.length }
  }

  // Open the palette while a `/command` token runs from the composer's start to the caret.
  function detectSlash() {
    const { text, caret } = textAndCaret()
    const q = slashQueryAt(text, caret)
    if (q === null || !slashCommands.value.length) { slashOpen.value = false; return }
    slashQuery.value = q
    slashIndex.value = 0
    slashOpen.value = true
  }

  // `byKey`: Enter or Tab. False when the key is not taken: the draft is a typed
  // `/model` or `/effort` and another row is highlighted, so Enter sends it.
  // Editing a sent message keeps the old rules: the command is text there.
  function selectSlash(cmd: string, byKey = false): boolean {
    const { text, caret } = textAndCaret()
    slashOpen.value = false
    const editing = !!editingMessage.value
    if (byKey && !editing && typedOwnedSlashWins(text, cmd)) return false
    const next = pickSlashCommand(text, caret, slashQuery.value, cmd)
    // `model` and `effort` open the model picker (useRunSettingsSlash): the typed
    // `/mo` goes, the text after the caret stays; focus goes to the picker. While
    // the session loads the picker cannot open, and the typed `/mo` stays.
    const owned = editing ? null : puppeteerOwnedSlash(`/${cmd}`)
    if (owned) {
      if (openForSlash(owned) && next) followUpInput.value = text.slice(caret).trimStart()
      return true
    }
    if (!next) return true
    followUpInput.value = next.text
    nextTick(() => {
      const el = composerEl.value
      if (el) { el.focus(); el.setSelectionRange(next.caret, next.caret) }
    })
    return true
  }

  // `detectSlash` sets `slashOpen` on every keystroke; the watch fires only on a
  // change, so typing in an open palette never scans again.
  watch(slashOpen, (open) => {
    if (!open) return
    void refreshSlashScope(project.value?.id)
    // A live Codex run re-reads its skills, plugins and prompts; the list comes back on the stream.
    const s = session.value
    if (effectiveEngine.value === 'codex' && s?.status === 'running') {
      invoke(CMD_REFRESH_CODEX_SLASH, { runId: s.runId }).catch((e) => console.warn('[slash] codex refresh failed', s.runId, e))
    }
  })
  // A new session has no CLI list: scan the disk on mount so the first `/` already offers
  // skills and commands added since the cached list was taken.
  watch([() => project.value?.id, () => cliSlashCommands.value === null], ([id, noCli]) => {
    if (noCli) void refreshSlashScope(id)
  }, { immediate: true })
  const slashScope = computed(() => slashScopeIndex(
    scanCache.get(GLOBAL_KEY) ?? [],
    project.value ? scanCache.get(project.value.id) ?? [] : [],
    effectiveEngine.value,
  ))
  const slashRows = computed(() => metaRows.value ?? toSlashRows(slashItems.value, slashScope.value, t('run.slashAlsoGlobal')))

  return { slashOpen, slashIndex, slashItems, slashRows, detectSlash, selectSlash }
}
