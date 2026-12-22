// Names for the menu-bar / tray window list. Pure (no stores, no i18n instance) so
// node --test can load it; the caller injects the translator.

export type Translate = (key: string, named?: Record<string, unknown>) => string

// Native menu rows don't wrap; keep long run titles from blowing the menu wide.
export const MAX_LABEL = 60
export function clip(text: string): string {
  return text.length > MAX_LABEL ? `${text.slice(0, MAX_LABEL - 1)}…` : text
}

// The label shown for a window in the switcher. Some window kinds carry a
// genuinely meaningful OS title — a session (the run name), a file viewer (the
// file's basename), the permission window (its kind title) and the create window
// ("New Note") — so those use the live title, falling back to a
// generic name. Every other kind gets a fixed, localized name keyed off its label
// prefix. Creation-time placeholders ("Puppeteer", "New — Puppeteer") never count as
// meaningful: they only show until the window sets its real title.
export function windowNameFor(windowLabel: string, osTitle: string, t: Translate): string {
  const title = osTitle.trim()
  const meaningful = title && title !== 'Puppeteer' && !title.endsWith('— Puppeteer') ? title : ''

  if (windowLabel === 'main') return t('tray.mainWindow')
  if (windowLabel.startsWith('session-')) return meaningful || t('tray.untitledSession')
  if (windowLabel.startsWith('permission-')) return meaningful || t('permission.window.title')
  if (windowLabel.startsWith('fileviewer-')) return meaningful || t('tray.fileWindow')
  if (windowLabel === 'item-create') return meaningful || t('tray.newItem')
  // The Notes window; never a note's title (it may show the vault).
  if (windowLabel === 'secret-notes') return t('tray.noteListWindow')
  if (windowLabel === 'slack-threads') return meaningful || t('slackThread.window.title')
  if (windowLabel === 'pr-inbox') return meaningful || t('prInbox.window.title')
  if (windowLabel === 'calendar') return meaningful || t('calendar.window.title')
  // Its title is the "Settings › group › section" trail; the switcher just says Settings.
  if (windowLabel === 'settings') return t('nav.settings')
  if (windowLabel === 'stats') return t('stats.title')
  // Unknown / future window kind: best effort — its title, else the raw label.
  return meaningful || windowLabel
}
