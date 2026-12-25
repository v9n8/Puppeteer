// en and vi must hold the same keys and the same named placeholders, or vi silently
// falls back to en / shows a sentence missing its {name}. Pure, so a test can import
// it (check-i18n-messages.mjs runs at top level).

// `{'@'}` literals do not match: the quotes are not word characters.
const PLACEHOLDER = /\{\s*([\w.]+)\s*\}/g

/** Sorted, de-duplicated placeholder names; plural branches pooled, so `a | b` vs `a` is equal. */
export function placeholders(message) {
  return [...new Set([...message.matchAll(PLACEHOLDER)].map((m) => m[1]))].sort()
}

/** a, b: Map<key, message>. Keys only in a, only in b, and shared keys whose placeholders differ. */
export function compareLocales(a, b) {
  const onlyA = [...a.keys()].filter((key) => !b.has(key))
  const onlyB = [...b.keys()].filter((key) => !a.has(key))
  const placeholderDiff = [...a.keys()].filter(
    (key) => b.has(key) && placeholders(a.get(key)).join() !== placeholders(b.get(key)).join(),
  )
  return { onlyA, onlyB, placeholderDiff }
}
