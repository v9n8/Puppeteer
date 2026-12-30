import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { formChromeOf, loaderNamesOf } from './form-chrome-core.mjs'
import { repoRelative, repoRoot } from './restyle-core.mjs'

let cachedBaseline

// Read once per process: an editor's ESLint server needs a restart after the
// baseline is regenerated. A missing file counts as an empty baseline.
function defaultBaseline() {
  if (cachedBaseline) return cachedBaseline
  try {
    const file = new URL('./no-raw-form-chrome.baseline.json', import.meta.url)
    cachedBaseline = JSON.parse(readFileSync(file, 'utf8'))
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
    cachedBaseline = { files: {} }
  }
  return cachedBaseline
}

export default {
  meta: {
    type: 'suggestion',
    docs: {
      description:
        'Disallow hand-made form chrome: typography in the static class of a native <label>, and, in the static class or the string literals ' +
        'and object keys of :class, an uppercase heading with wide tracking and a Loader2 / LoaderCircle icon with animate-spin. ' +
        'Offenders listed in no-raw-form-chrome.baseline.json are tolerated per file and kind, by count; an extra occurrence in a file is reported at its position.',
    },
    schema: [
      {
        type: 'object',
        properties: { baseline: { type: 'object' } },
        additionalProperties: false,
      },
    ],
    messages: {
      labelTypography:
        '<label> is styled with "{{tokens}}". A field label is FormField\'s label; a label that wraps a Checkbox or ToggleSwitch keeps the text style on an inner <span>. See src/components/ui/DESIGN_SYSTEM.md (Forms).',
      shoutingHeading:
        '"{{tokens}}" makes a shouting heading. Use SectionLabel (sentence case) for a group heading, or Badge for a tag. See src/components/ui/DESIGN_SYSTEM.md (Group headings).',
      bareSpinner:
        '<{{tag}}> with animate-spin is a bare spinner. Use <Spinner> while loading and the icon otherwise. See src/components/ui/DESIGN_SYSTEM.md (Loading).',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services?.defineTemplateBodyVisitor) return {}
    const code = context.sourceCode.text
    const loaderNames = loaderNamesOf(code)
    const baseline = context.options[0]?.baseline ?? defaultBaseline()
    const allowed = baseline.files?.[repoRelative(context.filename, fileURLToPath(repoRoot))] ?? {}
    const seen = new Map()
    return services.defineTemplateBodyVisitor({
      VElement(node) {
        for (const hit of formChromeOf(node, code, loaderNames)) {
          const count = (seen.get(hit.kind) ?? 0) + 1
          seen.set(hit.kind, count)
          if (count <= (allowed[hit.kind]?.count ?? 0)) continue
          context.report({
            loc: hit.attr.loc,
            messageId: hit.kind,
            data: { tag: hit.tag, tokens: hit.tokens.join(' ') },
          })
        }
      },
    })
  },
}
