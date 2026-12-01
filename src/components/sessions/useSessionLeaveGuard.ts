// Leaving the Session on screen (another Session, another Project, another
// screen) unmounts its file viewers and drops their unsaved edits, so ask first.
// Route changes are caught by one router guard. The run screen also switches
// Session without the router (History, workers, new session, fork, handoff,
// fetch): those entry points are wrapped with `guard` (useRunSession).
import { onUnmounted } from 'vue'
import { useRouter } from 'vue-router'
import { useTabDiscard } from '@/composables/useTabDiscard'
import { runsLeftByRoute } from '@/lib/tabDiscard'

export function useSessionLeaveGuard() {
  const router = useRouter()
  const { confirmLeave } = useTabDiscard()

  // The last guard before a route commits: a screen that opens in its own window
  // instead (Settings, PR Inbox…) has turned the navigation away by then, so the
  // user is never asked about a switch that does not happen.
  const removeGuard = router.beforeResolve((to, from) => confirmLeave(runsLeftByRoute(from, to)))
  onUnmounted(removeGuard)

  /**
   * `fn` runs once the edits it would drop may go. `keep` names the Session still
   * on screen after the call (null: none, a new one opens).
   */
  function guard<A extends unknown[]>(
    fn: (...args: A) => Promise<void>,
    keep: (...args: A) => string | null,
  ): (...args: A) => Promise<void> {
    return async (...args) => {
      const kept = keep(...args)
      if (await confirmLeave((runId) => runId !== kept)) await fn(...args)
    }
  }

  return { guard }
}
