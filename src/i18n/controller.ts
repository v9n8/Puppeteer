import { registerMessages, type LocaleFiles } from './core'

/**
 * The phone controller's i18n: only the namespaces its own screens and the
 * shared components it renders (StreamLog, DiffView, components/ui, …) read,
 * instead of every desktop string. A namespace missing here shows as raw keys
 * on the phone; controllerGraph.test.mjs lists any the controller's files use.
 *
 * English only: the controller has no way to pick a language yet (the Host's
 * appearance frame carries theme and palette, not the locale), so Vietnamese
 * would be dead weight. Adding it means a language source plus a lazy `vi` glob.
 */
export { i18n } from './core'

// Vite needs a literal glob pattern.
registerMessages(
  'en',
  import.meta.glob(
    './locales/en/{agents,common,conductor,controller,dateTimePicker,errors,features,infraImpact,item,misc,permission,precompact,run,settings,streamLog}.json',
    { eager: true },
  ) as LocaleFiles,
)
