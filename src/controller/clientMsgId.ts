/**
 * One `client_msg_id` per composer draft (a turn on a run, the first turn of a
 * new session, a long paste). Pure (no Vue): App.vue keeps one {@link DraftIds}
 * for turns and one for pastes.
 *
 * On a weak network the Host can apply a turn and lose its ack; the draft stays
 * and the user sends it again. Re-sending the same draft reuses its id, so the
 * Host answers `duplicate_request` with the first result instead of applying
 * it twice. A changed draft is a new message and gets a new id; an accepted
 * draft's id is dropped.
 */
import type { CmdPayload } from './protocol.ts'

/** Ack reason: the Host already applied this id (accepted, with its result). */
export const DUPLICATE_REASON = 'duplicate_request'
/** Ack reason: the same id is still being applied; try again shortly. */
export const IN_FLIGHT_REASON = 'in_flight'

/** Targets remembered at once; the least recently used one is forgotten. */
export const DRAFT_TARGETS = 16

/** Remembers one pending draft's id per target (`run:<id>`, `project:<id>`, a
 * run id for pastes), so leaving a draft for another and coming back keeps it. */
export interface DraftIds {
  /** The draft's id: the remembered one for the same fingerprint, else a new one. */
  idFor(target: string, fingerprint: string): string
  /** The draft was accepted: forget its id. */
  done(target: string, fingerprint: string): void
}

let fallbackSeq = 0

/** A fresh id within the Host's rule (1–64 chars of `[A-Za-z0-9_-]`). */
export function newClientMsgId(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') return crypto.randomUUID()
  fallbackSeq += 1
  return `m-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 12)}-${fallbackSeq}`
}

export function createDraftIds(newId: () => string = newClientMsgId, max = DRAFT_TARGETS): DraftIds {
  const slots = new Map<string, { fingerprint: string; id: string }>()
  return {
    idFor(target, fingerprint) {
      let slot = slots.get(target)
      if (slot?.fingerprint !== fingerprint) slot = { fingerprint, id: newId() }
      // Re-insert so the Map's order is least recently used first.
      slots.delete(target)
      slots.set(target, slot)
      while (slots.size > max) slots.delete(slots.keys().next().value as string)
      return slot.id
    },
    done(target, fingerprint) {
      if (slots.get(target)?.fingerprint === fingerprint) slots.delete(target)
    },
  }
}

interface DraftTurn {
  text: string
  mentions: string[]
  attachments: { name: string; mime: string; data_base64: string }[]
}

/** 32-bit FNV-1a: tells two images with the same name and size apart. */
function contentHash(s: string): string {
  let h = 0x811c9dc5
  for (let i = 0; i < s.length; i++) {
    h ^= s.charCodeAt(i)
    h = Math.imul(h, 0x01000193)
  }
  return (h >>> 0).toString(36)
}

/** A turn draft. The action is left out on purpose: a re-send may switch
 * between `start_run` and `send_chat_message` as the run's state changes, and
 * must keep its id. */
export function turnFingerprint(t: DraftTurn): string {
  const images = t.attachments.map((a) => [a.name, a.mime, a.data_base64.length, contentHash(a.data_base64)])
  return JSON.stringify([t.text, t.mentions, images])
}

/** Tag a turn command with its draft's id; the fingerprint to pass to `done`. */
export function tagTurn(ids: DraftIds, target: string, cmd: CmdPayload, turn: DraftTurn): string {
  const fp = turnFingerprint(turn)
  cmd.client_msg_id = ids.idFor(target, fp)
  return fp
}

/** A duplicate ack for a turn on `sentRunId`: the Host already has the turn, so
 * replay the run (it shows the turn once) instead of echoing it. Only while the
 * user is still on that run: `open_run` also moves the Host's focus there. */
export function onDuplicateTurn(
  sentRunId: string,
  viewingRunId: string | null,
  view: { openRun: (id: string) => void; markRunning: (id: string) => void },
): void {
  if (viewingRunId !== sentRunId) return
  view.markRunning(sentRunId)
  view.openRun(sentRunId)
}
