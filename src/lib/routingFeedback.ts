// 👍 / 👎 on a sub-agent's or a worker's result card (QO-08): the user's rating
// decides how the routing policy counts that work, over every other signal
// (src-tauri/src/runs/routing/feedback.rs). Kept free of Vue / DOM / `@/`
// imports so it can be unit-tested with `node --test`.

/** One ended piece of work of a run, as `get_routing_feedback` returns it. */
export interface RoutingRating {
  /** The sub-agent's `Agent` call id, or the worker's run id. */
  target: string
  kind: 'subagent' | 'worker'
  /** 1 good, -1 not acceptable, null = not rated. */
  value: number | null
}

/** A button's value; `0` (sent to `set_routing_feedback`) removes the rating. */
export type RatingButton = 1 | -1

/** The card's work in the run's list; none → it has not ended (or is not recorded): no buttons. */
export function ratingOf(list: readonly RoutingRating[], target: string): RoutingRating | undefined {
  return list.find((r) => r.target === target)
}

/** What a click stores: the clicked rating, or 0 when it was already the one set. */
export function nextRating(current: number | null, clicked: RatingButton): RatingButton | 0 {
  return current === clicked ? 0 : clicked
}

/** The tooltip of a button: what a click on it does now. */
export function ratingTitleKey(current: number | null, button: RatingButton): string {
  if (current === button) return 'routingFeedback.clear'
  return button === 1 ? 'routingFeedback.good' : 'routingFeedback.bad'
}
