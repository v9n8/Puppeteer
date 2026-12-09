#!/usr/bin/env node
// Terraform config scan, run by the APP (AU-09) before it lets a terraform
// command that evaluates the config or runs providers (init / plan / …) run
// with the linked cloud credentials. The app calls this with its own node, on
// the same cwd and argv it is about to run terraform with, so the result is no
// client claim:
//
//   node terraform-scan-cli.mjs <cwd> -- <terraform argv...>
//
// Prints one JSON line and exits 0:
// `{"detected":bool,"hits":["file:kind",...],"providers":[...],"unchecked":["file:kind",...]}`
// — external code (`terraform-scan.mjs`), then providers outside the allowlist
// and what could not be checked (`terraform-providers.mjs`).
// Bad usage exits 2; the app treats any non-zero exit, a timeout or output it
// cannot parse (a missing field included) as a failed scan (fail-closed).

import { pathToFileURL } from 'node:url'
import { scanTerraformProviders } from './terraform-providers.mjs'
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
 * The scan result for one terraform call. A scanner crash counts as detected
 * (external code) or unchecked (providers).
 * @param {string} cwd
 * @param {string[]} argv
 */
export function scanCall(cwd, argv) {
  let external
  try {
    external = scanTerraformExternalCode(terraformWorkDir(argv, cwd))
  } catch {
    external = { detected: true, hits: ['.:scan-error'] }
  }
  let providers
  try {
    providers = scanTerraformProviders(cwd, argv)
  } catch {
    providers = { providers: [], unchecked: ['.:scan-error'] }
  }
  return { ...external, ...providers }
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const parsed = parseArgs(process.argv.slice(2))
  if (!parsed) {
    process.stderr.write('usage: terraform-scan-cli.mjs <cwd> -- <terraform argv...>\n')
    process.exit(2)
  }
  process.stdout.write(`${JSON.stringify(scanCall(parsed.cwd, parsed.argv))}\n`)
}
