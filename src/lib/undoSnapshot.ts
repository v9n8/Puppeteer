// What a bulk action must remember to undo itself: each run's own value before the
// change, so Undo gives every run back its own (runs picked together may differ).

export interface FieldSnapshot<V> {
  id: string
  value: V | null
}

/** Each run's current `field`; a missing value is `null`. */
export function captureField<T extends { id: string }, K extends keyof T>(runs: T[], field: K): FieldSnapshot<NonNullable<T[K]>>[] {
  return runs.map((run) => ({ id: run.id, value: (run[field] ?? null) as NonNullable<T[K]> | null }))
}

/** Each run's current unread mark. */
export function captureUnread(runs: { id: string }[], isUnread: (runId: string) => boolean): { id: string; unread: boolean }[] {
  return runs.map((run) => ({ id: run.id, unread: isUnread(run.id) }))
}
