import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { loadPrimitives, repoRelative, repoRoot, restylesOf } from './restyle-core.mjs'

let cachedBaseline
let cachedPrimitives

// Read once per process: an editor's ESLint server needs a restart after the
// baseline is regenerated. A missing file counts as an empty baseline.
function defaultBaseline() {
  if (cachedBaseline) return cachedBaseline
  try {
    const file = new URL('./no-primitive-restyle.baseline.json', import.meta.url)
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
        'Disallow restyling a UI primitive with formal classes at the call site (bg-, text-, border, rounded, shadow, ring, padding, height, font). ' +
        'Layout classes are allowed. Only static class attributes are checked: a dynamic :class is not inspected. ' +
        'Offenders listed in no-primitive-restyle.baseline.json are tolerated per file and token, by count; an extra occurrence in a file is reported at its position.',
    },
    schema: [
      {
        type: 'object',
        properties: { baseline: { type: 'object' } },
        additionalProperties: false,
      },
    ],
    messages: {
      restyle:
        '<{{tag}}> is restyled with "{{token}}". Add a variant or prop to the primitive instead; only layout classes (margin, width, flex, gap, ...) are allowed here. See src/components/ui/DESIGN_SYSTEM.md.',
    },
  },
  create(context) {
    const services = context.sourceCode.parserServices
    if (!services?.defineTemplateBodyVisitor) return {}
    cachedPrimitives ??= loadPrimitives()
    const baseline = context.options[0]?.baseline ?? defaultBaseline()
    const allowed = baseline.files?.[repoRelative(context.filename, fileURLToPath(repoRoot))] ?? {}
    const seen = new Map()
    return services.defineTemplateBodyVisitor({
      VElement(node) {
        for (const hit of restylesOf(node, cachedPrimitives)) {
          const count = (seen.get(hit.token) ?? 0) + 1
          seen.set(hit.token, count)
          if (count <= (allowed[hit.token]?.count ?? 0)) continue
          context.report({
            loc: hit.attr.loc,
            messageId: 'restyle',
            data: { tag: hit.tag, token: hit.token },
          })
        }
      },
    })
  },
}
