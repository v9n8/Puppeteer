#!/usr/bin/env node
// Terraform external-code scan, run by the APP (AU-09) before it lets an
// evaluating terraform command (plan / validate / console) run with the linked
// cloud credentials. The app calls this with its own node, on the same cwd and
// argv it is about to run terraform with, so the result is no client claim:
//
//   node terraform-scan-cli.mjs <cwd> -- <terraform argv...>
//
// Prints one JSON line `{"detected":bool,"hits":["file:kind",...]}` and exits 0.
// Bad usage exits 2; the app treats any non-zero exit, a timeout or output it
// cannot parse as detected (fail-closed). The scanner itself (and its fixtures)
// is `terraform-scan.mjs`, shared with nothing else now.

import { pathToFileURL } from 'node:url'
import { scanTerraformExternalCode, terraformWorkDir } from './terraform-scan.mjs'

/**
 * `{cwd, argv}` from the CLI arguments (without node + script), or null.
 * @param {string[]} args
 */
export function parseArgs(args) {
  const [cwd, sep, ...argv] = args
  if (!cwd || sep !== '--') return null
  return { cwd, argv }
}

/**
 * The scan result for one terraform call. A scanner crash counts as detected.
 * @param {string} cwd
 * @param {string[]} argv
 */
export function scanCall(cwd, argv) {
  try {
    return scanTerraformExternalCode(terraformWorkDir(argv, cwd))
  } catch {
    return { detected: true, hits: ['.:scan-error'] }
  }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const parsed = parseArgs(process.argv.slice(2))
  if (!parsed) {
    process.stderr.write('usage: terraform-scan-cli.mjs <cwd> -- <terraform argv...>\n')
    process.exit(2)
  }
  process.stdout.write(`${JSON.stringify(scanCall(parsed.cwd, parsed.argv))}\n`)
}
