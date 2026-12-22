import { createI18n } from 'vue-i18n'

/**
 * The i18n instance with no messages of its own. Each page registers the
 * namespaces it renders: the desktop app every one (`@/i18n`), the phone
 * controller only its own (`@/i18n/controller`). Shared modules that only call
 * `t` at run time import this file, so they do not pull the desktop's strings
 * into the controller.
 *
 * Messages are split one JSON file per namespace under
 * `locales/<lang>/<namespace>.json`. Namespace = the file's base name, so
 * `locales/en/settings.json` becomes the `settings.*` message tree,
 * referenced as `t('settings.title')`.
 */
export type Locale = 'en' | 'vi'

export const SUPPORTED_LOCALES: { value: Locale; label: string }[] = [
  { value: 'en', label: 'English' },
  { value: 'vi', label: 'Tiếng Việt' },
]

export type LocaleFiles = Record<string, { default: Record<string, unknown> }>

function buildMessages(files: LocaleFiles): Record<string, unknown> {
  const messages: Record<string, unknown> = {}
  for (const path in files) {
    // path looks like './locales/en/settings.json' → namespace 'settings'
    const namespace = path.split('/').pop()!.replace('.json', '')
    messages[namespace] = files[path].default
  }
  return messages
}

export const i18n = createI18n({
  legacy: false,
  locale: 'en',
  fallbackLocale: 'en',
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  messages: { en: {}, vi: {} } as any,
})

/** Add the namespaces of `files` (from `import.meta.glob`) to `locale`. */
export function registerMessages(locale: Locale, files: LocaleFiles) {
  i18n.global.mergeLocaleMessage(locale, buildMessages(files))
}

/** Switch the active language app-wide. Safe to call with any string. */
export function setLocale(locale: string) {
  const next: Locale = locale === 'vi' ? 'vi' : 'en'
  ;(i18n.global.locale as unknown as { value: Locale }).value = next
  document.documentElement.setAttribute('lang', next)
}
