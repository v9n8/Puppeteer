// The composer as a drop zone for History sessions (SE-17, lib/sessionContextDrag):
// accepted sessions go in as the same `@session:<short>` tokens the popup
// inserts, at the caret when the textarea had focus, else at the end. When the
// agent cannot read sessions (sessionReadBlocked), "Attach summary" adds each
// session's questions and final answers as a quote card instead; it is never sent
// by itself.
import { computed, nextTick, ref, watch, type ComputedRef, type Ref } from 'vue'
import { entryOrTextQuote } from '@/lib/quote'
import { appendDraftQuote } from '@/lib/quoteAppend'
import { registerSessionDropZone, sessionDropOver } from '@/lib/sessionContextDrag'
import {
  DIGEST_PAGE_LIMIT, claimDigestIds, clipDigestTitle, digestRefusal, dropReasons, filterDroppedSessions,
  insertSessionTokens, readSessionDigest, type DropRejectReason,
} from '@/lib/sessionContextDrop'
import { sessionToken, type SessionMention } from '@/lib/sessionMentions'
import { backendErrorText } from '@/lib/backendError'
import { useSideChatsStore } from '@/stores/sideChats'
import type { RunSessionCore } from './useRunSessionCore'

const REASON_KEY: Record<DropRejectReason, string> = {
  referenced: 'referenced', self: 'self', unavailable: 'unavailable',
  other_project: 'otherProject', worker: 'worker', side_chat: 'sideChat',
}

export function useComposerSessionDrop(core: RunSessionCore, deps: {
  composerEl: Ref<HTMLTextAreaElement | null>
  followUpInput: Ref<string>
  sessions: ComputedRef<SessionMention[]>
  blocked: ComputedRef<boolean>
}) {
  const { t, toast, runsStore, projectId, currentRunId } = core
  const { composerEl, followUpInput, sessions, blocked } = deps
  const sideChats = useSideChatsStore()

  const zone = ref<HTMLElement | null>(null)
  const active = computed(() => !!zone.value && sessionDropOver.value === zone.value)
  watch(zone, (el, _old, onCleanup) => {
    if (el) onCleanup(registerSessionDropZone(el, onDrop))
  })

  function onDrop(ids: string[], focusedAtStart: Element | null) {
    const { accepted, rejected } = filterDroppedSessions(ids, {
      runs: runsStore.runMeta, list: sessions.value, projectId: projectId.value, selfId: currentRunId.value,
      sideChatIds: sideChats.ids, draft: followUpInput.value,
    })
    if (accepted.length) {
      const el = composerEl.value
      // A textarea that never had focus reports caret 0: append instead of prepending.
      const caret = el && focusedAtStart === el ? el.selectionStart : followUpInput.value.length
      const next = insertSessionTokens(followUpInput.value, caret, accepted.map(sessionToken))
      followUpInput.value = next.text
      void nextTick(() => {
        const box = composerEl.value
        if (box) { box.focus(); box.setSelectionRange(next.caret, next.caret) }
      })
    }
    const reasons = dropReasons(rejected)
    const parts = reasons.length
      ? [t('run.sessionDrop.skipped', { reasons: reasons.map((r) => t(`run.sessionDrop.reason.${REASON_KEY[r]}`)).join(', ') })]
      : []
    if (accepted.length && blocked.value) {
      const acceptedIds = accepted.map((s) => s.id)
      toast.info([...parts, t('run.sessionDrop.blocked')].join(' '), 8000, {
        label: t('run.sessionDrop.attachSummary'),
        run: () => void attachSummary(acceptedIds),
      })
    } else if (parts.length) {
      toast.info(parts[0], 4000)
    }
  }

  // Sessions whose summary is being read: a second click (row button, toast) adds no second card.
  const reading = new Set<string>()

  /** One quote card per session: its finished turns' prompts and final answers. */
  async function attachSummary(ids: string[]) {
    // The card goes to the session the click was made in, even if the user moves on during the read.
    const runId = currentRunId.value
    if (!runId) return
    for (const id of claimDigestIds(ids, reading)) {
      try {
        await attachOne(runId, id)
      } finally {
        reading.delete(id)
      }
    }
  }

  async function attachOne(runId: string, id: string) {
    const refusal = digestRefusal(id, sessions.value, sideChats.ids)
    const s = sessions.value.find((m) => m.id === id)
    if (refusal || !s) {
      toast.error(t(refusal === 'side_chat' ? 'run.sessionDrop.digestRefusedSideChat' : 'run.sessionDrop.digestRefused'))
      return
    }
    const title = clipDigestTitle(s.title || t('palette.untitledSession'))
    try {
      const excerpt = await readSessionDigest(
        (after) => runsStore.getRunLogForward(id, after, DIGEST_PAGE_LIMIT),
        {
          head: t('run.sessionDrop.digestHead', { title }),
          cutNote: t('run.sessionDrop.digestCut', { title }),
          labels: { question: t('run.digest.question'), answer: t('run.digest.answer') },
        },
      )
      if (!excerpt) {
        toast.info(t('run.sessionDrop.digestEmpty', { title }))
        return
      }
      appendDraftQuote(runId, entryOrTextQuote(crypto.randomUUID(), excerpt, null, null))
      toast.success(t('run.sessionDrop.digestAdded'))
    } catch (e) {
      toast.error(t('errors.session.digestFailed'), undefined, undefined, backendErrorText(e, t))
    }
  }

  return { zone, active, attachSummary }
}
