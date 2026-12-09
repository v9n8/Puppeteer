// The answer a "new note" window (views/ItemWindow.vue) gives to each request (a prefill,
// or a plain reopen without text) sent by lib/itemWindow: an open window takes it, a
// window that already asked the OS to close cannot, and the opener then sends it to a
// fresh window. Kept free of Vue / Tauri / `@/`
// imports so `node --test` can load it.

/** `accepted`: kept (or the fields were already filled: never clobbered); `closing`: lost with the window. */
export type PrefillAnswer = 'accepted' | 'closing'

/** Payload of ITEM_WINDOW_PREFILL_ACK. */
export interface PrefillAck {
  requestId: string
  answer: PrefillAnswer
}

/** The window side: once it has asked to close for good, a prefill would go with it. */
export function prefillAnswer(closingForGood: boolean): PrefillAnswer {
  return closingForGood ? 'closing' : 'accepted'
}

/** The opener side: anything but `accepted` (no answer included) sends the prefill to a fresh window. */
export function needsFreshWindow(answer: PrefillAnswer | null): boolean {
  return answer !== 'accepted'
}

/**
 * Collects the answer to one prefill. Feed every ITEM_WINDOW_PREFILL_ACK payload to
 * `onAck` (answers to other requests are ignored); `answer` resolves with the first
 * matching answer, or null after `timeoutMs`.
 */
export function prefillAckWaiter(
  requestId: string,
  timeoutMs: number,
): { onAck: (payload: unknown) => void; answer: Promise<PrefillAnswer | null> } {
  let settle: (a: PrefillAnswer | null) => void = () => {}
  const answer = new Promise<PrefillAnswer | null>((resolve) => {
    const timer = setTimeout(() => resolve(null), timeoutMs)
    settle = (a) => {
      clearTimeout(timer)
      resolve(a)
    }
  })
  const onAck = (payload: unknown) => {
    const ack = payload as Partial<PrefillAck> | null
    if (ack?.requestId !== requestId) return
    if (ack.answer === 'accepted' || ack.answer === 'closing') settle(ack.answer)
  }
  return { onAck, answer }
}

/** Polls `isGone` every `stepMs` until it is true (→ true) or `timeoutMs` has passed (→ false). */
export async function waitUntilGone(
  isGone: () => Promise<boolean>,
  timeoutMs: number,
  stepMs: number,
): Promise<boolean> {
  const deadline = Date.now() + timeoutMs
  for (;;) {
    if (await isGone()) return true
    if (Date.now() >= deadline) return false
    await new Promise((r) => setTimeout(r, stepMs))
  }
}
