// Add / delete tones of every diff view (inline and split diffs, git patches,
// worker diffs, permission previews, +N / −N counts) in one place, so the
// views cannot drift apart. Light-theme text shades are the lightest that reach 4.5:1
// on every background they sit on (diffToneContrast.test.mjs); dark parts are untouched.
// Full literals only: Tailwind finds classes by scanning source text.

/** Row background. */
export const DIFF_ADD_ROW = 'bg-emerald-500/10 dark:bg-emerald-500/8'
export const DIFF_DEL_ROW = 'bg-red-500/10 dark:bg-red-500/8'
/** Line text. */
export const DIFF_ADD_TEXT = 'text-emerald-800 dark:text-emerald-100/90'
export const DIFF_DEL_TEXT = 'text-red-700 dark:text-red-200/90'
/** +/− marker and +N / −N counts. */
export const DIFF_ADD_STAT = 'text-emerald-800 dark:text-emerald-400/80'
export const DIFF_DEL_STAT = 'text-red-700 dark:text-red-400/80'
/** Permission preview: block background and its +/− gutter. */
export const DIFF_ADD_BLOCK = 'bg-emerald-500/10 dark:bg-emerald-500/5'
export const DIFF_DEL_BLOCK = 'bg-red-500/10 dark:bg-red-500/5'
export const DIFF_ADD_GUTTER = 'bg-emerald-500/15 text-emerald-800 dark:bg-emerald-500/10 dark:text-emerald-400/70'
export const DIFF_DEL_GUTTER = 'bg-red-500/15 text-red-800 dark:bg-red-500/10 dark:text-red-400/70'
/** Worker diff: background and text of a whole patch line. */
export const DIFF_ADD_LINE = 'bg-emerald-500/10 text-emerald-800 dark:bg-emerald-500/5 dark:text-emerald-200/90'
export const DIFF_DEL_LINE = 'bg-red-500/10 text-red-700 dark:bg-red-500/5 dark:text-red-200/90'
