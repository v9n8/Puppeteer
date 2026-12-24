// The composer's `@session` mentions over the project's sessions (lib/sessionMentions):
// the popup's rows, the chips, the reference rows under the textarea and the
// prompt's reference block. Same shape as useComposerPrMention.
// The list is `runMeta`, the app-wide run cache, not the init a session reports,
// so a Codex session offers the same sessions as a Claude one.
// With `ownSideChats` (the session composer only, SE-40) the session's own side
// chats join the list (lib/sideChatRefs): offered after the sessions, a row that
// opens the side chat, a block of their own in the prompt.
import { computed, nextTick, onBeforeUnmount, type Ref } from 'vue'
import {
  matchSessionMentions, projectSessions, sessionOf, sessionReadBlocked, sessionReferenceBlocks, sessionToken,
  findSessionRefs, type SessionMention,
} from '@/lib/sessionMentions'
import { registerSideChatRefComposer } from '@/lib/sideChatRefActions'
import { openSideChatRefAnywhere } from '@/lib/sideChatWindowHost'
import { appendRefToken, sessionBlocksFor, sideChatRefCount, sideChatRefRowText, withSideChats } from '@/lib/sideChatRefs'
import type { ComposerRefRow } from './useComposerPrMention'
import { useComposerSessionDrop } from './useComposerSessionDrop'
import type { RunSessionCore } from './useRunSessionCore'
import { sessionsWithSideChats, useSideChatDigest, useSideChatRefs } from './useSideChatRefs'

const BLOCKING_FEATURE = {
  session_search: 'sessions.cross_session_search',
  builtin_mcp: 'library.builtin_mcp_puppeteer',
} as const

export function useComposerSessionMention(
  core: RunSessionCore,
  deps: { composerEl: Ref<HTMLTextAreaElement | null>; followUpInput: Ref<string>; ownSideChats: boolean },
) {
  const { t, toast, runsStore, projectId, currentRunId, features } = core

  const sessions = computed<SessionMention[]>(() =>
    projectSessions(runsStore.runMeta.values(), projectId.value, currentRunId.value))
  const sides = useSideChatRefs(core, deps.ownSideChats)
  // Sessions and side chats, shorts unique over both: what the chips, rows and prompt resolve.
  const merged = computed(() => withSideChats(sessions.value, sides.sources.value, currentRunId.value ?? ''))
  // The sessions with those shorts: a pick or a drop inserts a token the merged list resolves.
  const sessionList = computed(() => merged.value.list.filter((m) => !m.sideOf))
  const digest = useSideChatDigest(core)

  function sessionItems(query: string): SessionMention[] {
    // Each its own limit: many sessions never push the side chats out.
    return [...matchSessionMentions(sessionList.value, query), ...matchSessionMentions(merged.value.offered, query)]
  }

  /** The chip resolver's answer for `session:<id>` (the token without its `@`). */
  function sessionChipResolve(raw: string): string | null {
    return sessionOf(raw, merged.value.list) ? raw : null
  }

  // The reference is sent anyway; the row says which switch lets the agent read it.
  const blockedWarning = computed(() => {
    const blocked = sessionReadBlocked(
      features.isOn('sessions.cross_session_search'),
      features.isOn('library.builtin_mcp_puppeteer'),
    )
    if (!blocked) return undefined
    return t('run.sessionMention.blocked', {
      feature: t(`features.prop.${BLOCKING_FEATURE[blocked]}`),
      section: t('settings.sections.features'),
    })
  })
  // Drag and drop takes sessions only: it still refuses a side chat.
  const drop = useComposerSessionDrop(core, {
    composerEl: deps.composerEl, followUpInput: deps.followUpInput, sessions: sessionList, blocked: computed(() => !!blockedWarning.value),
  })

  const fromOf = (id: string) => sides.sources.value.find((s) => s.id === id)?.from ?? 0

  function sideChatRow(m: SessionMention): ComposerRefRow {
    const mainRunId = m.sideOf!
    return {
      key: `session:${m.id}`,
      label: t('run.sideChat.title'),
      title: sideChatRefRowText(m, { untitled: t('run.sideChat.untitled'), closed: t('run.sideChat.refClosed') }),
      warning: blockedWarning.value,
      action: blockedWarning.value
        ? { label: t('run.sessionDrop.attachSummary'), run: () => void digest.attach(m, fromOf(m.id)) }
        : undefined,
      // Shown where the side chat lives: beside this composer, or in its own window (SE-41, from a pop-out too).
      open: {
        label: t('run.sideChat.refOpen'),
        run: () => (m.archived ? toast.info(t('run.sideChat.refClosedToast')) : openSideChatRefAnywhere(mainRunId, m.id, projectId.value)),
      },
    }
  }

  function refRows(text: string): ComposerRefRow[] {
    return findSessionRefs(text, merged.value.list).map((s) => s.sideOf ? sideChatRow(s) : ({
      key: `session:${s.id}`,
      label: sessionToken(s),
      title: s.title || t('palette.untitledSession'),
      warning: blockedWarning.value,
      action: blockedWarning.value
        ? { label: t('run.sessionDrop.attachSummary'), run: () => void drop.attachSummary([s.id]) }
        : undefined,
    }))
  }

  /**
   * The blocks of a message sent to `runId`, awaited by the send: built for that
   * run even when the session on screen changes meanwhile, and a side chat the
   * list lacks (a reload, a failed read) is looked up afresh.
   */
  function blocksFor(runId: string, text: string): Promise<string[]> {
    if (!deps.ownSideChats) return Promise.resolve(referenceBlocks(text))
    return sessionBlocksFor(runId, text, { runId: currentRunId.value, list: merged.value.list }, (id) => {
      const projectOfRun = runsStore.runMeta.get(id)?.project_id ?? projectId.value
      return sessionsWithSideChats(projectSessions(runsStore.runMeta.values(), projectOfRun, id), id, text)
    })
  }

  /** `sideChats: false`: a send whose agent cannot read this session's side chats (a fork) leaves them out. */
  function referenceBlocks(text: string, opts?: { sideChats?: boolean }): string[] {
    const list = opts?.sideChats === false ? merged.value.list.filter((m) => !m.sideOf) : merged.value.list
    return sessionReferenceBlocks(text, list)
  }

  // "Add to session" from the side chat panel beside this composer (lib/sideChatRefActions).
  function addSideChatRef(sideRunId: string): 'added' | 'already' {
    const list = merged.value.list
    if (findSessionRefs(deps.followUpInput.value, list).some((m) => m.id === sideRunId)) return 'already'
    const m = list.find((s) => s.id === sideRunId)
    deps.followUpInput.value = appendRefToken(deps.followUpInput.value, sessionToken(m ?? { id: sideRunId, short: sideRunId, title: null, archived: false }))
    void nextTick(() => {
      const el = deps.composerEl.value
      if (!el) return
      const end = deps.followUpInput.value.length
      el.focus()
      el.setSelectionRange(end, end)
    })
    return 'added'
  }
  if (deps.ownSideChats) onBeforeUnmount(registerSideChatRefComposer({ runId: () => currentRunId.value, add: addSideChatRef }))

  return {
    sessionItems, sessionChipResolve, refRows, referenceBlocks, blocksFor,
    sideChatRefCount: (text: string) => sideChatRefCount(text, merged.value.list),
    sessionDrop: { zone: drop.zone, active: drop.active },
  }
}
