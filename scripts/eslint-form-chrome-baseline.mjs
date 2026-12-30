#!/usr/bin/env node
/**
 * Baseline of the puppeteer/no-raw-form-chrome lint rule: the native labels,
 * shouting headings and bare spinners kept on purpose when the rule landed (the
 * labels that wrap a Checkbox / ToggleSwitch, a radio card, a search-field frame,
 * and the inline timeout field of a worktree script row).
 * The rule tolerates them, per file and kind, by count
 * (eslint-rules/no-raw-form-chrome.baseline.json).
 *
 *   node scripts/eslint-form-chrome-baseline.mjs          regenerate the baseline
 *   node scripts/eslint-form-chrome-baseline.mjs --check  exit 1 on any offender
 *                                                         beyond the baseline, and
 *                                                         on a stale entry
 *
 * Same mechanism as scripts/eslint-restyle-baseline.mjs, whose pure functions it
 * reuses: lint:check already fails on a new offender, this also fails on a stale
 * entry. The baseline only shrinks: regenerate it after fixing offenders, never
 * to hide a new one.
 */
import { readdirSync, readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import tseslint from 'typescript-eslint'
import { formChromeOf, isFormChromeFile, loaderNamesOf } from '../eslint-rules/form-chrome-core.mjs'
import { repoRoot } from '../eslint-rules/restyle-core.mjs'
import { vueParser } from '../eslint-rules/vue-parser.mjs'
import { buildBaseline, compareToBaseline, toCountsOnly } from './eslint-restyle-baseline.mjs'

export { buildBaseline, compareToBaseline, toCountsOnly }

const BASELINE_FILE = new URL('../eslint-rules/no-raw-form-chrome.baseline.json', import.meta.url)

/** Parse every checked src/**.vue and list its template's offenders as { file, token: kind, line }. */
export function collectOffenders(root = repoRoot) {
  const srcDir = fileURLToPath(new URL('src/', root))
  const rels = readdirSync(srcDir, { recursive: true })
    .map((entry) => `src/${String(entry).replaceAll('\\', '/')}`)
    .filter(isFormChromeFile)
    .sort()
  const offenders = []
  for (const file of rels) {
    const code = readFileSync(new URL(file, root), 'utf8')
    const loaderNames = loaderNamesOf(code)
    // The TS parser, as in lint: a `:class` with `!` or `as` has no expression
    // without it, and its spin / heading tokens would not be counted.
    const options = { parser: tseslint.parser, ecmaVersion: 'latest', sourceType: 'module' }
    const body = vueParser.parseForESLint(code, options).ast.templateBody
    const visit = (node) => {
      if (node.type !== 'VElement') return
      for (const hit of formChromeOf(node, code, loaderNames)) offenders.push({ file, token: hit.kind, line: hit.line })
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
      console.error(`new form chrome: ${e.file} ${e.token} x${e.count} (baseline ${e.allowed}) at line(s) ${e.lines.join(', ')}`)
    }
    for (const e of stale) {
      console.error(`stale baseline: ${e.file} ${e.token} lists ${e.allowed}, found ${e.count}`)
    }
    if (added.length) {
      console.error('Use FormField, SectionLabel or Spinner instead (src/components/ui/DESIGN_SYSTEM.md).')
    }
    if (stale.length) {
      console.error('Fixed offenders are still in the baseline: run `node scripts/eslint-form-chrome-baseline.mjs` and commit the result.')
    }
    if (added.length || stale.length) process.exit(1)
    console.log(`form chrome baseline ok: ${offenders.length} known offender(s).`)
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
