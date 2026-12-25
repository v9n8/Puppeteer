// The project's files in the composer: `@` autocomplete, matching a path in the
// log to a project file, asking whether a path exists, and opening a file.
// The `@` popup also offers the session's skills and MCP servers (lib/mentionSources);
// a `#` opens it on the cached PRs instead (useComposerPrMention), and the project's
// sessions (useComposerSessionMention).
// Split out of useRunComposer.
import { ref, computed, watch, nextTick, type Ref } from 'vue'
import type { ProjectEntry } from '@/stores/runs'
import { useProjectFilesStore } from '@/stores/projectFiles'
import { createPathChecker, matchProjectFile } from '@/lib/fileLinks'
import { keepIndexInList } from '@/lib/listCursor'
import { composerMentionSources, matchMentionSources, sourceMatcher, type MentionSource } from '@/lib/mentionSources'
import { prMentionAt, prToken, type CachedPr } from '@/lib/prMentions'
import { sessionToken, type SessionMention } from '@/lib/sessionMentions'
import type { StreamEntry } from '@/lib/streamEvents'
import { openSessionFile } from './openSessionFile'
import { useComposerPrMention } from './useComposerPrMention'
import { useComposerSessionMention } from './useComposerSessionMention'
import type { RunSessionCore } from './useRunSessionCore'

export interface ComposerMentionDeps {
  composerEl: Ref<HTMLTextAreaElement | null>
  followUpInput: Ref<string>
  historyEntries: Ref<StreamEntry[]>
  /** The session composer's side chat chips (SE-46); set: its own side chats join the `@session` list (SE-40). */
  sideChats?: Ref<string[]>
}

/** A row of the `@` popup (a skill / MCP server, a session, a project file or folder) or the `#` popup (a PR). */
export type MentionItem = MentionSource | { kind: 'file'; path: string; is_dir: boolean } | { kind: 'pr'; pr: CachedPr }
  | { kind: 'session'; session: SessionMention }

export function useComposerMention(core: RunSessionCore, deps: ComposerMentionDeps) {
  const { runsStore, project, currentRunId, currentStatus, sessionRoot, liveEntries } = core
  const { composerEl, followUpInput, historyEntries } = deps

  // ── @-mention file/folder autocomplete ───────────────────────────────────
  // Cached by project path in a store (RT-22), so a remount on project switch
  // reuses the list instead of walking the folder again.
  const projectFilesStore = useProjectFilesStore()
  const projectFiles = computed(() => projectFilesStore.entries(project.value?.path))
  // Moves only when the list changes or the path checker forgets its answers
  // (`forgetPathAnswers`). The log's v-memo keys on it, so finalized messages
  // re-run file-link detection when the list arrives late or grows, and ask again
  // about a path an earlier answer called missing (the list leaves ignored files
  // out, so a file made there since would otherwise stay text). Both counts only
  // go up for one project, so their sum moves whenever either does.
  const pathAnswersCleared = ref(0)
  const fileListVersion = computed(() => projectFilesStore.version(project.value?.path) + pathAnswersCleared.value)
  const mentionOpen = ref(false)
  const mentionQuery = ref('')
  const mentionStart = ref(0) // index of the `@` in followUpInput
  const mentionIndex = ref(0)
  // `pr` while the popup lists PRs for a `#` token.
  const mentionMode = ref<'at' | 'pr'>('at')
  const MENTION_LIMIT = 50
  const prMention = useComposerPrMention(core, mentionOpen, mentionMode)
  const sessionMention = useComposerSessionMention(core, { composerEl, followUpInput, sideChats: deps.sideChats ?? null })

  async function ensureProjectFiles(force = false) {
    // `force` is passed when a new @-mention session starts or a turn ends, so
    // newly-added files show up; the list changes only if the walk differs.
    const path = project.value?.path
    if (path) await projectFilesStore.ensure(path, force)
  }

  // Whether bare paths in the log's prose and prompts name real files, for those
  // the project list doesn't know (outside the project, ignored, new).
  const pathChecker = createPathChecker((paths) => {
    const root = sessionRoot.value
    return root ? runsStore.statPaths(root, paths) : Promise.resolve(paths.map(() => false))
  })
  function forgetPathAnswers() {
    pathChecker.clear()
    pathAnswersCleared.value++
  }
  watch(sessionRoot, forgetPathAnswers)

  // A turn that just ended may have created files: reload so they link, and
  // forget "no such file" answers given while it ran.
  watch([currentRunId, currentStatus], ([id, status], [prevId, prevStatus]) => {
    if (id === prevId && prevStatus === 'running' && status !== 'running') {
      forgetPathAnswers()
      ensureProjectFiles(true)
    }
  })

  // ── Opening a file ────────────────────────────────────────────────────────
  // Every file opens in its own OS window (FileViewerWindow), never in a modal
  // over the conversation: reading a file is something you do ALONGSIDE the run,
  // and a modal covered the very output that made you click it. One window per
  // file, so several can sit side by side; reopening the same file focuses the
  // window already showing it.

  // Set of known project file paths, for resolving inline-code mentions.
  const projectFileSet = computed(() => new Set(projectFiles.value.map(e => !e.is_dir && e.path).filter(Boolean) as string[]))

  // Resolve a raw inline-code token (e.g. `src/foo.ts` or just `foo.ts`) to a
  // project file path, or null when it doesn't name a real file.
  function fileMatcher(raw: string): string | null {
    return matchProjectFile(raw, projectFileSet.value, sessionRoot.value)
  }

  /** Whether `path` (absolute, or relative to the Session root) is a file the viewer can open. */
  async function fileExists(path: string): Promise<boolean> {
    const root = sessionRoot.value
    if (!root || !path) return false
    try {
      const [hit] = await runsStore.statPaths(root, [path])
      return !!hit
    } catch {
      return false
    }
  }

  /** Show a file (optionally scrolled to `line`) as a tab of this Session. */
  function openFile(path: string, line?: number | null) {
    openSessionFile(sessionRoot.value, currentRunId.value, path, line ?? null)
  }

  // Score an entry against the query. Higher = more relevant; -1 = no match.
  // Order of preference: exact basename > basename prefix > basename substring >
  // path substring > fuzzy subsequence over the path. This is what lets the file
  // you're actually typing surface ahead of alphabetically-earlier paths that
  // merely contain the same characters (the old code just took the first 50 in
  // alphabetical order, so deep/late matches never showed up).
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
    // Fuzzy: every query char appears in order somewhere in the path.
    let qi = 0
    for (let i = 0; i < lp.length && qi < q.length; i++) {
      if (lp[i] === q[qi]) qi++
    }
    if (qi === q.length) return 200 - lp.length * 0.01
    return -1
  }

  const mentionFiles = computed<ProjectEntry[]>(() => {
    const q = mentionQuery.value.toLowerCase()
    const src = projectFiles.value
    if (!q) return src.slice(0, MENTION_LIMIT)
    const scored: Array<{ e: ProjectEntry; s: number }> = []
    for (const e of src) {
      const s = scoreMention(e.path, q)
      if (s >= 0) scored.push({ e, s })
    }
    // Highest score first; ties keep the (alphabetical) source order.
    scored.sort((a, b) => b.s - a.s)
    return scored.slice(0, MENTION_LIMIT).map((x) => x.e)
  })

  // Skills and MCP servers from the session's init: the live session's once it has
  // one, else the log on screen. None before the first init or for Codex → files only.
  const mentionSourceList = computed(() => composerMentionSources(liveEntries.value, historyEntries.value))
  const matchSource = computed(() => sourceMatcher(mentionSourceList.value))

  // Skills / MCP servers first, then sessions, then files; the keys walk this one list.
  const mentionItems = computed<MentionItem[]>(() => mentionMode.value === 'pr'
    ? prMention.prItems(mentionQuery.value).map((pr): MentionItem => ({ kind: 'pr', pr }))
    : [
        ...matchMentionSources(mentionSourceList.value, mentionQuery.value),
        ...sessionMention.sessionItems(mentionQuery.value).map((session): MentionItem => ({ kind: 'session', session })),
        ...mentionFiles.value.map((e): MentionItem => ({ kind: 'file', path: e.path, is_dir: e.is_dir })),
      ])
  // The list can shrink while the popup stays open (a file list refresh, a live init
  // with fewer skills); keep the highlighted row on a real item.
  watch(() => mentionItems.value.length, (n) => { mentionIndex.value = keepIndexInList(mentionIndex.value, n) })

  // The composer's chips: a project file, a skill / MCP server name or a session
  // (last, so a file wins). `fileMatcher` stays files-only because the log uses it
  // to turn tokens into file links.
  function mentionChipResolve(raw: string): string | null {
    return fileMatcher(raw) ?? matchSource.value(raw) ?? sessionMention.sessionChipResolve(raw)
  }

  // Detect an active `@token` immediately before the caret (no whitespace inside).
  function detectMention() {
    const el = composerEl.value
    if (!el) { mentionOpen.value = false; return }
    const caret = el.selectionStart ?? 0
    // Read from the DOM element, not the v-model ref: during IME composition Vue
    // keeps `followUpInput` stale until `compositionend`, which would make the
    // query empty and surface the first-50 (alphabetical) files instead.
    const text = el.value
    const pr = prMentionAt(text, caret)
    if (pr) {
      mentionMode.value = 'pr'
      mentionStart.value = pr.start
      mentionQuery.value = pr.query
      mentionIndex.value = 0
      mentionOpen.value = true
      return
    }
    mentionMode.value = 'at'
    let i = caret - 1
    while (i >= 0) {
      const ch = text[i]
      if (ch === '@') break
      if (ch === ' ' || ch === '\n' || ch === '\t') { mentionOpen.value = false; return }
      i--
    }
    if (i < 0 || text[i] !== '@') { mentionOpen.value = false; return }
    // `@` must start a token (preceded by whitespace or be at the very start).
    const prev = i > 0 ? text[i - 1] : ''
    if (prev && !/\s/.test(prev)) { mentionOpen.value = false; return }
    const wasOpen = mentionOpen.value
    mentionStart.value = i
    mentionQuery.value = text.slice(i + 1, caret)
    mentionIndex.value = 0
    mentionOpen.value = true
    // Refresh the file list when a mention session first opens (not on every
    // keystroke) so files added to the folder since the last session appear.
    ensureProjectFiles(!wasOpen)
  }

  function selectMention(item: MentionItem | undefined) {
    if (!item) return
    const el = composerEl.value
    const caret = el?.selectionStart ?? followUpInput.value.length
    const text = followUpInput.value
    const before = text.slice(0, mentionStart.value)
    const after = text.slice(caret)
    // A side chat is a chip beside the attachments (SE-46): the typed `@query` goes, no token comes.
    if (item.kind === 'session' && item.session.sideOf) {
      followUpInput.value = before + after
      mentionOpen.value = false
      sessionMention.addSideChatChip(item.session.id)
      nextTick(() => {
        if (el) { el.focus(); el.setSelectionRange(before.length, before.length) }
      })
      return
    }
    const insert = item.kind === 'pr' ? `${prToken(item.pr)} `
      : item.kind === 'session' ? `${sessionToken(item.session)} `
      : item.kind === 'file' ? `@${item.path}${item.is_dir ? '/' : ''} ` : `@${item.name} `
    followUpInput.value = before + insert + after
    mentionOpen.value = false
    nextTick(() => {
      const pos = before.length + insert.length
      if (el) { el.focus(); el.setSelectionRange(pos, pos) }
    })
  }

  // Insert a file mention (`@path`) into the composer. Reached from the shared
  // file menu — the explorer's right-click AND a file window's ⋯ menu — which
  // broadcasts it, because the composer only exists here in the main window.
  // Inserts at the caret when the composer is focused, otherwise appends.
  function mentionFileInComposer(path: string) {
    const el = composerEl.value
    const cur = followUpInput.value
    const focused = el && document.activeElement === el
    const caret = focused ? (el!.selectionStart ?? cur.length) : cur.length
    const before = cur.slice(0, caret)
    const after = cur.slice(caret)
    const sep = before.length && !/\s$/.test(before) ? ' ' : ''
    const insert = `${sep}@${path} `
    followUpInput.value = before + insert + after
    mentionOpen.value = false
    nextTick(() => {
      const pos = (before + insert).length
      if (el) { el.focus(); el.setSelectionRange(pos, pos) }
    })
  }

  // The `#` PR and `@session` parts the composer, its keys and its send read; one
  // object so a reference kind joins here, not in useRunComposer.
  const mentionPopup = computed(() => prMention.popupView(mentionItems.value.length))
  const mentionRefs = {
    popup: mentionPopup, isPrRef: prMention.isPrRef, isForeignPr: prMention.isForeignPr,
    refRows: (text: string) => [...prMention.refRows(text), ...sessionMention.refRows(text)],
    referenceBlocks: (text: string, opts?: { sideChats?: boolean }) =>
      [...prMention.referenceBlocks(text), ...sessionMention.referenceBlocks(text, opts)],
    sideChatRefCount: sessionMention.sideChatRefCount, sideChatChips: sessionMention.sideChatChips,
    // A send's blocks for its run; the PRs read before any wait, for the session the send began on.
    blocksFor: async (runId: string, text: string, sideChats: readonly string[] = []) => {
      const pr = prMention.referenceBlocks(text)
      return [...pr, ...await sessionMention.blocksFor(runId, text, sideChats)]
    },
    openPrInbox: prMention.openPrInbox,
    sessionDropZone: sessionMention.sessionDrop.zone, sessionDropActive: sessionMention.sessionDrop.active,
  }

  return {
    mentionRefs, fileListVersion, mentionOpen, mentionIndex, MENTION_LIMIT, ensureProjectFiles, pathChecker, fileMatcher,
    mentionChipResolve, fileExists, openFile, mentionItems, detectMention, selectMention, mentionFileInComposer,
  }
}
