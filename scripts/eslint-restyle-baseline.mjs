#!/usr/bin/env node
/**
 * Baseline of the puppeteer/no-primitive-restyle lint rule: the primitives that
 * were already restyled before the rule existed. The rule tolerates them, per
 * file and token, by count (eslint-rules/no-primitive-restyle.baseline.json).
 *
 *   node scripts/eslint-restyle-baseline.mjs          regenerate the baseline
 *   node scripts/eslint-restyle-baseline.mjs --check  exit 1 on any offender
 *                                                     beyond the baseline, and
 *                                                     on a baseline that lists
 *                                                     more than exists
 *
 * Why --check as well: the rule is an error, so `pnpm lint:check` already fails
 * on a new offender, but eslint cannot see a stale entry (fixed offender still
 * counted). This walks all of src/ (parse only, no type info) and fails on one:
 * left alone it would let the same offender come back unnoticed. The baseline
 * only shrinks: regenerate it after fixing offenders, never to hide a new one.
 */
import { readdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { isCheckedFile, loadPrimitives, repoRoot, restylesOf } from '../eslint-rules/restyle-core.mjs'
import { vueParser } from '../eslint-rules/vue-parser.mjs'

const BASELINE_FILE = new URL('../eslint-rules/no-primitive-restyle.baseline.json', import.meta.url)

const byText = (a, b) => (a < b ? -1 : a > b ? 1 : 0)

/** offenders: [{ file, token, line }] -> { version, files: { file: { token: { count, lines } } } }, sorted. */
export function buildBaseline(offenders) {
  const grouped = new Map()
  for (const { file, token, line } of offenders) {
    const tokens = grouped.get(file) ?? new Map()
    tokens.set(token, [...(tokens.get(token) ?? []), line])
    grouped.set(file, tokens)
  }
  const files = {}
  for (const file of [...grouped.keys()].sort(byText)) {
    files[file] = {}
    for (const token of [...grouped.get(file).keys()].sort(byText)) {
      const lines = grouped.get(file).get(token).sort((a, b) => a - b)
      files[file][token] = { count: lines.length, lines }
    }
  }
  return { version: 1, files }
}

/**
 * The file keeps only counts: the rule and --check compare by count and print the
 * current lines, so stored line numbers would only drift and add noise to diffs.
 */
export function toCountsOnly(baseline) {
  const files = {}
  for (const [file, tokens] of Object.entries(baseline.files)) {
    files[file] = Object.fromEntries(Object.entries(tokens).map(([token, { count }]) => [token, { count }]))
  }
  return { ...baseline, files }
}

/** `added`: more occurrences than the baseline allows; `stale`: the baseline lists more than exist. */
export function compareToBaseline(offenders, baseline) {
  const current = buildBaseline(offenders).files
  const listed = baseline.files ?? {}
  const added = []
  const stale = []
  for (const file of new Set([...Object.keys(current), ...Object.keys(listed)])) {
    const tokens = new Set([...Object.keys(current[file] ?? {}), ...Object.keys(listed[file] ?? {})])
    for (const token of tokens) {
      const now = current[file]?.[token]
      const count = now?.count ?? 0
      const allowed = listed[file]?.[token]?.count ?? 0
      if (count > allowed) added.push({ file, token, count, allowed, lines: now.lines })
      else if (count < allowed) stale.push({ file, token, count, allowed })
    }
  }
  const order = (a, b) => byText(a.file, b.file) || byText(a.token, b.token)
  return { added: added.sort(order), stale: stale.sort(order) }
}

/** Parse every checked src/**.vue (template only) and list its offenders. */
export function collectOffenders(root = repoRoot) {
  const primitives = loadPrimitives(root)
  const srcDir = fileURLToPath(new URL('src/', root))
  const rels = readdirSync(srcDir, { recursive: true })
    .map((entry) => `src/${String(entry).replaceAll('\\', '/')}`)
    .filter(isCheckedFile)
    .sort(byText)
  const offenders = []
  for (const file of rels) {
    const code = readFileSync(new URL(file, root), 'utf8')
    // parser: false skips the <script> block: only the template is needed.
    const body = vueParser.parseForESLint(code, { parser: false }).ast.templateBody
    const visit = (node) => {
      if (node.type !== 'VElement') return
      for (const hit of restylesOf(node, primitives)) offenders.push({ file, token: hit.token, line: hit.line })
      node.children.forEach(visit)
    }
    if (body) visit(body)
  }
  return offenders
}

function main(args) {
  const offenders = collectOffenders()
  if (args.includes('--check')) {
    const baseline = JSON.parse(readFileSync(BASELINE_FILE, 'utf8'))
    const { added, stale } = compareToBaseline(offenders, baseline)
    for (const e of added) {
      console.error(`new restyle: ${e.file} "${e.token}" x${e.count} (baseline ${e.allowed}) at line(s) ${e.lines.join(', ')}`)
    }
    for (const e of stale) {
      console.error(`stale baseline: ${e.file} "${e.token}" lists ${e.allowed}, found ${e.count}`)
    }
    if (added.length) {
      console.error('Add a variant or prop to the primitive instead of restyling it (src/components/ui/DESIGN_SYSTEM.md).')
    }
    if (stale.length) {
      console.error('Fixed offenders are still in the baseline: run `node scripts/eslint-restyle-baseline.mjs` and commit the result.')
    }
    if (added.length || stale.length) process.exit(1)
    console.log(`restyle baseline ok: ${offenders.length} known offender(s).`)
    return
  }
  const baseline = toCountsOnly(buildBaseline(offenders))
  writeFileSync(BASELINE_FILE, `${JSON.stringify(baseline, null, 1)}\n`)
  const files = Object.keys(baseline.files).length
  console.log(`wrote baseline: ${offenders.length} offender(s) in ${files} file(s).`)
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url))) {
  main(process.argv.slice(2))
}
