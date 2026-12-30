// Shared logic of the no-raw-form-chrome rule and its baseline script. No
// ESLint import here: the script reuses it with the parser alone.
import { TEXT_VISUAL, isCheckedFile, splitClass, utilityOf } from './restyle-core.mjs'

/** Message ids of the rule and keys of its baseline, in report order. */
export const KINDS = ['labelTypography', 'shoutingHeading', 'bareSpinner']

// The lucide export names of the two spinning loaders. `Loader` and
// `LoaderPinwheel` are other icons and stay allowed.
const LOADERS = new Set([
  'Loader2', 'Loader2Icon', 'LucideLoader2',
  'LoaderCircle', 'LoaderCircleIcon', 'LucideLoaderCircle',
])

const LABEL_TYPOGRAPHY = [TEXT_VISUAL, /^font-/, /^uppercase$/, /^tracking-/]
const isUppercase = (token) => utilityOf(token) === 'uppercase'
const isWideTracking = (token) => /^tracking-(wider|widest)$/.test(utilityOf(token))

/**
 * Files the rule applies to: those of no-primitive-restyle minus the phone UI,
 * which keeps its own touch styles (DESIGN_SYSTEM.md §5).
 */
export function isFormChromeFile(rel) {
  return isCheckedFile(rel) && !rel.startsWith('src/controller/')
}

/**
 * Tag names that render a loader in this file: the lucide names plus their
 * `as` aliases. Read from the file text, not the script AST, because the
 * baseline script parses the template only and must count what the rule counts.
 */
export function loaderNamesOf(code) {
  const names = new Set(LOADERS)
  for (const m of code.matchAll(/import\s*\{([^}]*)\}\s*from\s*['"]lucide-vue-next['"]/g)) {
    for (const entry of m[1].split(',')) {
      const [imported, local] = entry.trim().split(/\s+as\s+/)
      if (local && LOADERS.has(imported)) names.add(local.trim())
    }
  }
  return names
}

/** Whether `<component :is="...">` may render a loader (`:is="busy ? Loader2 : Check"`). */
function isLoaderComponent(element, code, loaderNames) {
  if (element.rawName !== 'component') return false
  const is = element.startTag.attributes.find(
    (attr) => attr.directive && attr.key.name.name === 'bind' && attr.key.argument?.name === 'is' && attr.value,
  )
  if (!is) return false
  const words = code.slice(is.value.range[0], is.value.range[1]).match(/[\w$]+/g) ?? []
  return words.some((word) => loaderNames.has(word))
}

/** Whether an attribute is `:class` / `v-bind:class`. */
function isClassBinding(attr) {
  return attr.directive && attr.key.name.name === 'bind' && attr.key.argument?.name === 'class' && attr.value
}

/**
 * Class tokens a `:class` expression may add: its string literals, template
 * parts and plain object keys (`{ 'animate-spin': busy }`, `x ? 'a b' : ''`).
 * The baseline script parses with the TS parser like lint does, so a binding with
 * `!` or `as` has an expression in both and they read the same tokens.
 */
function boundTokensOf(node, out = []) {
  if (node.type === 'Literal' && typeof node.value === 'string') out.push(...splitClass(node.value))
  else if (node.type === 'TemplateElement') out.push(...splitClass(node.value.cooked ?? node.value.raw))
  else if (node.type === 'Property' && !node.computed && node.key.type === 'Identifier') out.push(node.key.name)
  for (const [key, value] of Object.entries(node)) {
    if (key === 'parent') continue
    for (const child of Array.isArray(value) ? value : [value]) {
      if (typeof child?.type === 'string') boundTokensOf(child, out)
    }
  }
  return out
}

/**
 * Form chrome in the class of an element, one hit per kind. (a) reads the static
 * `class` only (a label's dynamic class is state, not a caption style); (b) and (c)
 * also read `:class`, where a spin or a shouting heading is usually switched on.
 */
export function formChromeOf(element, code, loaderNames) {
  const tag = element.rawName
  const sources = []
  for (const attr of element.startTag.attributes) {
    if (!attr.directive && attr.key.name === 'class' && attr.value) {
      sources.push({ attr, bound: false, tokens: splitClass(attr.value.value) })
    } else if (isClassBinding(attr) && attr.value.expression) {
      sources.push({ attr, bound: true, tokens: boundTokensOf(attr.value.expression) })
    }
  }
  const hits = []
  // Reported at the first class attribute that has a matching token.
  const report = (kind, from, matches) => {
    const tokens = [...new Set(from.flatMap((source) => source.tokens.filter(matches)))]
    if (!tokens.length) return
    const { attr } = from.find((source) => source.tokens.some(matches))
    hits.push({ kind, tag, tokens, line: attr.loc.start.line, attr })
  }
  if (tag === 'label') {
    report('labelTypography', sources.filter((source) => !source.bound), (t) =>
      LABEL_TYPOGRAPHY.some((re) => re.test(utilityOf(t))),
    )
  }
  const all = sources.flatMap((source) => source.tokens)
  if (all.some(isUppercase) && all.some(isWideTracking)) {
    report('shoutingHeading', sources, (t) => isUppercase(t) || isWideTracking(t))
  }
  if (loaderNames.has(tag) || isLoaderComponent(element, code, loaderNames)) {
    report('bareSpinner', sources, (t) => utilityOf(t) === 'animate-spin')
  }
  return hits
}
