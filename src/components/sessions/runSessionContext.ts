// RunView's session key, apart from useRunSession.ts so components that also
// render in the phone controller (the log's parts) can ask for the session
// without importing RunView's Tauri-bound parts.
import { inject, type InjectionKey } from 'vue'
import type { RunSession } from './useRunSession'

export const RUN_SESSION: InjectionKey<RunSession> = Symbol('runSession')

/** For components that also render outside RunView (the log in the phone controller). */
export function useRunSessionOptional(): RunSession | null {
  return inject(RUN_SESSION, null)
}
