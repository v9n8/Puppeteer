// The permission window answers three kinds of request, and only one of them
// asks for a permission: its OS title and header name the kind at the head of
// the queue (UX-135), the way PermissionPrompt tells them apart.

export type PermissionWindowKind = 'question' | 'plan' | 'permission'

/** The kind of the head request; null when nothing is waiting. */
export function permissionWindowKind(toolName: string | null | undefined): PermissionWindowKind | null {
  if (!toolName) return null
  if (toolName === 'AskUserQuestion') return 'question'
  if (toolName === 'ExitPlanMode') return 'plan'
  return 'permission'
}

/** The i18n key of a kind's window title. */
export function permissionWindowTitleKey(kind: PermissionWindowKind): string {
  if (kind === 'question') return 'permission.window.questionTitle'
  if (kind === 'plan') return 'permission.window.planTitle'
  return 'permission.window.title'
}

/**
 * The window's OS title: the kind title, then the session it belongs to, so the
 * tray, the menu bar and the Open windows card tell several windows apart.
 * "Puppeteer" until the window knows what it shows.
 */
export function permissionWindowTitle(kindTitle: string | null, sessionName?: string | null): string {
  if (!kindTitle) return 'Puppeteer'
  return sessionName ? `${kindTitle} — ${sessionName}` : kindTitle
}
