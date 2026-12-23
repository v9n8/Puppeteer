// The composer's `@session` mentions over the project's sessions (lib/sessionMentions):
// the popup's rows, the chips, the reference rows under the textarea and the
// prompt's reference block. Same shape as useComposerPrMention.
// The list is `runMeta`, the app-wide run cache, not the init a session reports,
// so a Codex session offers the same sessions as a Claude one.
import { computed, type Ref } from 'vue'
import {
  matchSessionMentions, projectSessions, sessionOf, sessionReadBlocked, sessionReferenceBlocks, sessionToken,
  findSessionRefs, type SessionMention,
} from '@/lib/sessionMentions'
import type { ComposerRefRow } from './useComposerPrMention'
import { useComposerSessionDrop } from './useComposerSessionDrop'
import type { RunSessionCore } from './useRunSessionCore'

const BLOCKING_FEATURE = {
  session_search: 'sessions.cross_session_search',
  builtin_mcp: 'library.builtin_mcp_puppeteer',
} as const

export function useComposerSessionMention(
  core: RunSessionCore,
  deps: { composerEl: Ref<HTMLTextAreaElement | null>; followUpInput: Ref<string> },
) {
  const { t, runsStore, projectId, currentRunId, features } = core

  const sessions = computed<SessionMention[]>(() =>
    projectSessions(runsStore.runMeta.values(), projectId.value, currentRunId.value))

  function sessionItems(query: string): SessionMention[] {
    return matchSessionMentions(sessions.value, query)
  }

  /** The chip resolver's answer for `session:<id>` (the token without its `@`). */
  function sessionChipResolve(raw: string): string | null {
    return sessionOf(raw, sessions.value) ? raw : null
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
  const drop = useComposerSessionDrop(core, { ...deps, sessions, blocked: computed(() => !!blockedWarning.value) })

  function refRows(text: string): ComposerRefRow[] {
    return findSessionRefs(text, sessions.value).map((s) => ({
      key: `session:${s.id}`,
      label: sessionToken(s),
      title: s.title || t('palette.untitledSession'),
      warning: blockedWarning.value,
      action: blockedWarning.value
        ? { label: t('run.sessionDrop.attachSummary'), run: () => void drop.attachSummary([s.id]) }
        : undefined,
    }))
  }

  function referenceBlocks(text: string): string[] {
    return sessionReferenceBlocks(text, sessions.value)
  }

  return { sessionItems, sessionChipResolve, refRows, referenceBlocks, sessionDrop: { zone: drop.zone, active: drop.active } }
}
