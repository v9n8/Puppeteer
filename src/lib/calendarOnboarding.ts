// Pure decisions of the Calendar screen's first-run wizard (CalendarOnboarding.vue):
// which step it opens on, the step bar, where "Back" goes, and the scope set a
// sign-in again from the Calendar screen asks for. No Vue / `@/` imports, so
// __tests__/calendarOnboarding.test.mjs runs them under plain node.

/** Step 1 says to create a project first, so the console's start page is enough. */
export const GOOGLE_CLOUD_CONSOLE_URL = 'https://console.cloud.google.com/'

/** The wizard's three steps, in order: OAuth client, sign-in, calendar choice. */
export type OnboardingStep = 'client' | 'signin' | 'pick'

const STEPS: readonly OnboardingStep[] = ['client', 'signin', 'pick']

export interface OnboardingInput {
  /** `integrations.google` is on (signing in needs it). */
  googleOn: boolean
  /** An OAuth client (Client ID / Secret) is saved. */
  hasClient: boolean
  accountCount: number
  /** Opened by the screen itself (no account yet) or by "+ Add Google account". */
  entry: 'screen' | 'add'
  /** The Calendar runs in its own window: the wizard lives in the main window only. */
  standalone: boolean
}

export interface OnboardingStart {
  /** `grid`: no wizard; `detached`: only "Connect in the main window". */
  step: 'grid' | 'detached' | 'client' | 'signin'
  signInDisabled: boolean
}

/** Signing in needs `integrations.google`; the wizard re-reads it as the switch changes. */
export function isSignInDisabled(googleOn: boolean): boolean {
  return !googleOn
}

/** First screen of the wizard for the current state. */
export function onboardingStart(s: OnboardingInput): OnboardingStart {
  const signInDisabled = isSignInDisabled(s.googleOn)
  if (s.entry === 'screen' && s.accountCount > 0) return { step: 'grid', signInDisabled }
  if (s.standalone) return { step: 'detached', signInDisabled }
  // Signing in needs a client, also for a further account when the saved one is gone.
  return { step: s.hasClient ? 'signin' : 'client', signInDisabled }
}

export type StepState = 'done' | 'current' | 'todo'

/** Step bar: the steps before the current one are done (a skipped step 1 too). */
export function onboardingBar(current: OnboardingStep): StepState[] {
  const at = STEPS.indexOf(current)
  return STEPS.map((_, i) => (i < at ? 'done' : i === at ? 'current' : 'todo'))
}

/**
 * Where "Back" goes: the previous step, `close` (back to the grid, when there is
 * one to go back to), or null (no button: with no account the wizard is the screen).
 */
export function onboardingBack(
  current: OnboardingStep | 'detached',
  first: OnboardingStep | 'detached',
  accountCount: number,
): OnboardingStep | 'close' | null {
  if (current === 'pick') return 'signin'
  if (current === 'signin' && first === 'client') return 'client'
  return accountCount > 0 ? 'close' : null
}

// Exactly what the calendar-only consent asks for. Google's full `calendar` scope is
// not in it: asking for the narrower pair again would take that one away.
const CALENDAR_ONLY_SCOPES = new Set([
  'https://www.googleapis.com/auth/calendar.readonly',
  'https://www.googleapis.com/auth/calendar.events',
  'https://www.googleapis.com/auth/userinfo.email',
  'openid',
])

/**
 * Scope set of a sign-in again started in the Calendar screen: `calendar` only
 * when the account holds nothing beyond Calendar + email. Any other scope (Drive,
 * Gmail, `drive.file`, the full `calendar`…) or an unknown / empty scope string
 * keeps the full consent (undefined), so signing in again from here never takes a
 * permission away.
 */
export function reauthScopeSet(scope: string | null | undefined): 'calendar' | undefined {
  const tokens = (scope ?? '').split(/\s+/).filter(Boolean)
  if (!tokens.length) return undefined
  return tokens.every(s => CALENDAR_ONLY_SCOPES.has(s)) ? 'calendar' : undefined
}
