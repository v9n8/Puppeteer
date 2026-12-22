import { registerMessages, type LocaleFiles } from './core'

/**
 * The desktop app's i18n: every namespace, in every language, loaded up front
 * via Vite glob. One JSON file per namespace (usually one per view/domain)
 * keeps each screen's strings isolated so multiple files can be edited
 * without JSON merge conflicts. The phone controller registers its own subset
 * instead (`./controller.ts`).
 */
export { i18n, setLocale, SUPPORTED_LOCALES, type Locale } from './core'

registerMessages('en', import.meta.glob('./locales/en/*.json', { eager: true }) as LocaleFiles)
registerMessages('vi', import.meta.glob('./locales/vi/*.json', { eager: true }) as LocaleFiles)
