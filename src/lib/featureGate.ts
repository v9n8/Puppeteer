// Feature toggles: the backend contract (src-tauri/src/features) plus the pure
// checks the sidebar, menus, router and pop-out windows share. Kept free of
// Vue / Tauri / `@/` imports so the helpers can be unit-tested with `node --test`.
//
// The backend resolves the tree (defaults, locks, module → prop); this side only
// reads it. Ids are matched whole, never split on `.`: a prop id may itself
// contain dots (`text_tools.selection.translate`).

import { backendErrorMessage } from './backendError.ts'

export const CMD_GET_FEATURES = 'get_features'
/** `{ id, enabled }` → the new tree. */
export const CMD_SET_FEATURE = 'set_feature'
/** `{ dryRun }` → ids it turns off; a dry run writes nothing. */
export const CMD_RESET_FEATURES = 'reset_features'
/** Broadcast after every write; the payload is the whole new tree. */
export const EVT_FEATURES_CHANGED = 'features:changed'

export type FeatureReasonKey =
  | 'features.reason.locked'
  | 'features.reason.module_off'
  | 'features.reason.missing_dependency'
  | 'features.reason.unavailable'

export interface PropState {
  /** Full id, `module.prop`. */
  id: string
  /** Saved value; `null` = never saved (the default applies). */
  stored: boolean | null
  effective: boolean
  locked: boolean
  /** Its module is locked off for this release (see {@link isFeatureUnavailable}). */
  unavailable: boolean
  default: boolean
  /** Full ids of dependencies that are off, while this prop is on. */
  degraded: string[]
  /** i18n key explaining a locked, unavailable, module-off or degraded prop. */
  reason_key: FeatureReasonKey | null
}

export interface ModuleState {
  module: string
  enabled: boolean
  /** Core: always on. */
  locked: boolean
  /** Locked off for this release: off with every prop, whatever is stored. */
  unavailable: boolean
  props: PropState[]
}

export type FeatureTree = ModuleState[]

/**
 * The Notes screen shows regular notes, secret notes or both: it is there while
 * either feature is on (a vault without regular notes is Secret only).
 */
export const NOTES_SCREEN_FEATURE = 'productivity.notes|productivity.secret_vault'

/**
 * Settings → Channels and the Threads screen: there while any chat source is on.
 * Every entry point to the screen uses this one id so they cannot drift (DV-90).
 */
export const CHANNELS_FEATURE = ['integrations.slack', 'integrations.discord', 'integrations.telegram'].join('|')

/**
 * Whether a module (`productivity`) or prop (`productivity.notes`) is on.
 * A prop inside a module that is off is already off in the tree; a prop with a
 * missing dependency stays on (degraded). An id the tree does not know is off.
 * `a|b` is on when any of them is (an entry two features share).
 */
export function isFeatureOn(tree: FeatureTree, id: string): boolean {
  if (id.includes('|')) return id.split('|').some((part) => isFeatureOn(tree, part))
  for (const m of tree) {
    if (m.module === id) return m.enabled
    const prop = m.props.find((p) => p.id === id)
    if (prop) return prop.effective
  }
  return false
}

/**
 * Whether a module or prop id is locked off for this release: no switch turns it
 * on, so no entry point to it is shown. Unknown ids and a tree not loaded yet are not.
 */
export function isFeatureUnavailable(tree: FeatureTree, id: string): boolean {
  for (const m of tree) {
    if (m.module === id) return m.unavailable === true
    const prop = m.props.find((p) => p.id === id)
    if (prop) return prop.unavailable === true
  }
  return false
}

/**
 * Whether `module` is in the tree and not locked off: what shows a module's own
 * screens and rows. Fails closed: a tree not loaded yet, or that failed to load,
 * offers nothing.
 */
export function isModuleAvailable(tree: FeatureTree, module: string): boolean {
  return tree.some((m) => m.module === module && m.unavailable !== true)
}

/** Items without a `feature`, plus those whose feature is on (order kept). */
export function filterByFeature<T extends { feature?: string }>(items: T[], tree: FeatureTree): T[] {
  return items.filter((item) => allowsFeature(tree, item.feature))
}

/** Ungated (`feature` unset) or on. */
export function allowsFeature(tree: FeatureTree, feature: string | undefined): boolean {
  return feature === undefined || isFeatureOn(tree, feature)
}

/**
 * True when `items[index]` starts a new group (and so gets a divider). Run on
 * the filtered list, so a hidden entry never leaves a doubled or dangling one.
 */
export function startsGroup(items: readonly { group: string }[], index: number): boolean {
  return index > 0 && items[index].group !== items[index - 1].group
}

interface GatedRoute {
  path: string
  feature?: string
}

/** The feature a path needs: that of the gated route it is, or lies under. */
export function routeFeature(path: string, routes: readonly GatedRoute[]): string | undefined {
  return routes.find((r) => r.feature && (path === r.path || path.startsWith(`${r.path}/`)))?.feature
}

/**
 * App-menu actions (lib/appMenu, also run by the tray's quick actions) that open
 * a gated window or tool. `go.<path>` actions follow their route instead.
 */
export const MENU_ACTION_FEATURES: Readonly<Record<string, string>> = {
  'file.newNote': 'productivity.notes',
  'window.noteList': 'productivity.notes',
  'window.secretNotes': 'productivity.secret_vault',
  'window.slackThreads': CHANNELS_FEATURE,
  'view.commandPalette': 'app.command_palette',
}

/** The feature an app-menu action needs, if any. */
export function menuActionFeature(id: string, routes: readonly GatedRoute[]): string | undefined {
  if (id.startsWith('go.')) return routes.find((r) => r.path === id.slice(3))?.feature
  return MENU_ACTION_FEATURES[id]
}

/** The tray's quick actions: app-menu action id → label key. */
const TRAY_QUICK_ACTIONS: readonly (readonly [string, string])[] = [['file.newNote', 'menu.newNote']]

/**
 * The tray quick actions the tree allows, or null while the tree has not loaded.
 * Every window pushes the tray, and a pop-out often pushes before its tree
 * arrives: an empty tree would send no actions and wipe the ones the tray holds.
 * On null the caller leaves the section out, so tray.rs keeps its cached one.
 */
export function trayQuickActions(tree: FeatureTree, loaded: boolean): (readonly [string, string])[] | null {
  if (!loaded) return null
  return TRAY_QUICK_ACTIONS.filter(([action]) => allowsFeature(tree, MENU_ACTION_FEATURES[action]))
}

// Query flag of each gated pop-out kind (App.vue) → its feature.
const POPOUT_FEATURES: readonly (readonly [string, string])[] = [
  ['prInboxWindow', 'code_hosting.pr_inbox'],
  ['calendarWindow', 'productivity.calendar'],
  // THE Notes window: regular notes, the vault, or both.
  ['secretNotesWindow', NOTES_SCREEN_FEATURE],
  ['slackWindow', CHANNELS_FEATURE],
  ['statsWindow', 'usage.stats'],
]

/** The feature a pop-out window needs, from its URL query (`?statsWindow=1`). */
export function popoutFeature(search: string): string | undefined {
  const q = new URLSearchParams(search)
  return POPOUT_FEATURES.find(([flag]) => q.get(flag) === '1')?.[1]
}

export interface PropRow {
  id: string
  /** The prop's own value — what it is back to once its module is on again. */
  checked: boolean
  /** Can be flipped here: not locked, its module on, not read-only. */
  editable: boolean
  /** Shown dimmed: locked, or its module is off. */
  muted: boolean
  reasonKey: FeatureReasonKey | null
  /** Full ids of the dependencies that are off (prop runs degraded). */
  degraded: string[]
}

export interface ModuleRow {
  module: string
  checked: boolean
  editable: boolean
  locked: boolean
  /** Locked off for this release: the module and its props stay off. */
  unavailable: boolean
  /** Props in effect, for the collapsed row. */
  onCount: number
  props: PropRow[]
}

/**
 * Props kept out of Settings → Features: the backend still gates on them (default
 * on), but the app has no screen for what they switch yet, so a switch would do
 * nothing visible. `library.groups`: Library groups have no UI.
 */
export const HIDDEN_PROPS: ReadonlySet<string> = new Set(['library.groups'])

/**
 * Rows of Settings → Features. A prop under a module that is off shows its own
 * stored value (turning the module back on restores it), not `effective`.
 */
export function featureRows(tree: FeatureTree): ModuleRow[] {
  return tree.map((m) => {
    const props = m.props.filter((p) => !HIDDEN_PROPS.has(p.id))
    return {
      module: m.module,
      checked: m.enabled,
      editable: !m.locked && !m.unavailable,
      locked: m.locked,
      unavailable: m.unavailable === true,
      onCount: props.filter((p) => p.effective).length,
      props: props.map((p) => ({
        id: p.id,
        // A stored "on" of a module locked off is kept for later, not shown as on.
        checked: !p.unavailable && (p.locked || (p.stored ?? p.default)),
        editable: !p.locked && m.enabled,
        muted: p.locked || !m.enabled,
        reasonKey: p.reason_key,
        degraded: p.degraded,
      })),
    }
  })
}

/**
 * Entry points outside the sidebar and menus — a button, tab, chip or panel —
 * and every feature each needs on. Kept in one table so a test can check every
 * id against the backend registry.
 */
export const ENTRY_FEATURES = {
  'run.linkedSlack': ['integrations.slack'],
  'run.linkedNotes': ['productivity.notes'],
  'run.conductorPanel': ['orchestration.conductor'],
  'item.note': ['productivity.notes'],
  'capture.slack': ['integrations.slack'],
  'capture.note': ['productivity.notes'],
  'note.makeSecret': ['productivity.secret_vault'],
} as const satisfies Record<string, readonly string[]>

export type GatedEntry = keyof typeof ENTRY_FEATURES

/** Every feature `entry` needs is on. */
export function entryOn(tree: FeatureTree, entry: GatedEntry): boolean {
  return ENTRY_FEATURES[entry].every((id) => isFeatureOn(tree, id))
}

/**
 * The tab (or filter) to show: `current` while it is still offered, else the
 * first one offered, `null` when none is.
 */
export function pickAvailable<K extends string>(current: K, offered: readonly K[]): K | null {
  return offered.includes(current) ? current : (offered[0] ?? null)
}

/** Where every turned-away destination lands (router guard, App.vue). */
export const FALLBACK_PATH = '/projects'

/**
 * Where to go when the feature of the page on screen is off (switched off while
 * it is open): {@link FALLBACK_PATH}, or `null` to stay.
 */
export function fallbackPath(path: string, routes: readonly GatedRoute[], tree: FeatureTree): string | null {
  return allowsFeature(tree, routeFeature(path, routes)) ? null : FALLBACK_PATH
}

/**
 * Switches that ask before they go on, with the i18n key holding the dialog's
 * `title` / `message` / `confirm`. The Global skills scope writes into HOME,
 * which the CLIs run outside Puppeteer read too.
 */
export const CONFIRM_ON: Readonly<Record<string, string>> = {
  'library.skills_global': 'features.confirmOn.skills_global',
}

/** The confirm dialog's i18n key when switching `id` to `enabled` needs one, else null. */
export function confirmOnKey(id: string, enabled: boolean): string | null {
  return enabled ? (CONFIRM_ON[id] ?? null) : null
}

type Translate = (key: string, params?: Record<string, unknown>) => string

/** i18n key of a module (`productivity`) or prop (`productivity.notes`) name. */
export function featureLabelKey(id: string): string {
  // Module ids have no dot; every prop id is `module.prop`.
  return id.includes('.') ? `features.prop.${id}` : `features.module.${id}`
}

/** The backend could not read a switch (`database_busy`), so the feature may well be on. */
function isFeatureSwitchBusy(err: unknown): boolean {
  return String(err).includes('database_busy:')
}

/**
 * Ids of a backend feature refusal (`feature_disabled: a[, b]`), else null.
 * Shared by the inline text and the toast so both read the same errors.
 * `database_busy` gives null: the switch could not be read, so it may be on.
 */
export function featureDisabledIds(err: unknown): string[] | null {
  if (isFeatureSwitchBusy(err)) return null
  return String(err).match(/feature_disabled: ([\w.]+(?:, [\w.]+)*)/)?.[1].split(', ') ?? null
}

/**
 * A readable message for the backend's feature refusals — `feature_disabled:
 * <id>[, <id>]` and `database_busy` (the switch could not be read, so the
 * feature may well be on) — or `null` for any other error.
 */
export function featureErrorMessage(err: unknown, t: Translate): string | null {
  if (isFeatureSwitchBusy(err)) return t('features.error.busy')
  const ids = featureDisabledIds(err)
  if (!ids) return null
  return t('features.error.disabled', { name: ids.map((id) => t(featureLabelKey(id))).join(', ') })
}

/** {@link featureErrorMessage}, else a coded backend error's message ({@link backendErrorMessage}), else the error as it came. */
export function errorText(err: unknown, t: Translate): string {
  return featureErrorMessage(err, t) ?? backendErrorMessage(err, t) ?? String(err)
}
