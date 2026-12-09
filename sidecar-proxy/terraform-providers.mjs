// Terraform provider scan, run by the app (through `terraform-scan-cli.mjs`)
// next to the external-code scan.
//
// A provider is a binary that terraform starts with the linked cloud
// credentials in its env. The app lets a provider-running command (`init`,
// `plan`, …) run without a prompt only when every provider the config can
// pull in is `hashicorp/<type>` on the Terraform or OpenTofu registry; this
// lists the others (`providers`) and what could not be checked (`unchecked`).
//
// Sources read, like Terraform: `required_providers` (HCL and `.tf.json`),
// implicit providers (a resource / data / ephemeral type prefix, `provider`
// blocks, `provider = x.y` references → `hashicorp/<name>` unless the same
// module maps the name), `.terraform.lock.hcl`, local module dirs
// (recursively, symlinks followed once), every module under
// `.terraform/modules`, and remote module sources (unknown until they are in
// Terraform's own `modules.json`). Then the CLI config / local mirror checks of
// `terraform-provider-install.mjs`.
// Fail-closed: a read error, a scan limit or a block that cannot be parsed
// with certainty is reported in `unchecked` (`file:kind`).

import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { parseHclBody } from './terraform-hcl.mjs'
import { localInstallItems } from './terraform-provider-install.mjs'
import { LOCAL_SOURCE_PREFIXES, MAX_DEPTH, MAX_FILES, parseJsonEntries, terraformWorkDir } from './terraform-scan.mjs'

const MAX_ITEMS = 20
const DEFAULT_HOST = 'registry.terraform.io'
const ALLOWED_HOSTS = new Set([DEFAULT_HOST, 'registry.opentofu.org'])
// `terraform_remote_state` / `terraform_data`: built into terraform, no binary.
const BUILTIN = 'terraform.io/builtin/terraform'
// Blocks whose first label is a resource type (`<provider>_<kind>`).
const TYPE_BLOCKS = new Set(['resource', 'data', 'ephemeral', 'action', 'list'])
const PROVIDER_FUNCTION = /\bprovider::([\p{L}_][\p{L}\p{N}_-]*)::/gu

/**
 * A provider source address, normalised like Terraform: no host means the
 * Terraform registry, a bare type means `hashicorp/<type>`, ASCII
 * case-insensitive. A non-ASCII source is never allowed and never folded
 * (Terraform's IDNA mapping could read `ｈａｓｈｉｃｏｒｐ` or `haſhicorp` as
 * `hashicorp`; the app's package hashing accepts strict ASCII names only), so
 * it is reported with those chars escaped.
 * @param {string} raw
 * @returns {{addr: string, allowed: boolean, label: string}}
 */
export function normaliseSource(raw) {
  if (/[^\x20-\x7e]/.test(String(raw))) {
    const addr = String(raw).trim()
    // Escaped, so the prompt shows no glyph that reads as `hashicorp`.
    const label = addr.replace(/[^\x20-\x7e]/gu, (c) => `\\u{${c.codePointAt(0).toString(16)}}`)
    return { addr, allowed: false, label }
  }
  const s = String(raw).trim().toLowerCase()
  const parts = s.split('/')
  if (parts.length > 3 || parts.some((p) => !p)) return { addr: s, allowed: false, label: String(raw).trim() }
  const [host, ns, type] =
    parts.length === 3 ? parts : parts.length === 2 ? [DEFAULT_HOST, ...parts] : [DEFAULT_HOST, 'hashicorp', parts[0]]
  const addr = `${host}/${ns}/${type}`
  const allowed = addr === BUILTIN || (ALLOWED_HOSTS.has(host) && ns === 'hashicorp')
  return { addr, allowed, label: host === DEFAULT_HOST ? `${ns}/${type}` : addr }
}

const isObj = (o) => o !== null && typeof o === 'object' && Array.isArray(o.entries)
// HCL JSON: each level may be an object or an array of objects; strings are
// `"//"` comments.
const objects = (v) => (Array.isArray(v) ? v : [v]).filter(isObj)
const typePrefix = (type) => type.split('_')[0]
const refRoot = (ref) => ref.split('.')[0]

// What one module dir needs from its files: `required` (local name → every
// `{source}` or `{bad: true}` seen, so a later or `*_override.tf` file cannot
// hide an earlier one), local names `used`, module `sources` (`null` for a
// non-literal one).
function newFacts() {
  return { required: new Map(), used: new Set(), sources: [] }
}

function requiredEntry(name, value, facts) {
  const set = (entry) => facts.required.set(name, [...(facts.required.get(name) ?? []), entry])
  if (value.str !== undefined) set({ source: name }) // legacy `aws = "~> 1.0"`
  else if (value.object) {
    const keys = value.object.map(([k]) => k)
    // Terraform reads a repeated key differently from a first-match scan.
    if (new Set(keys).size !== keys.length) return set({ bad: true })
    const src = value.object.find(([k]) => k === 'source')?.[1]
    if (!src) set({ source: name })
    else set(src.str !== undefined ? { source: src.str } : { bad: true })
  } else set({ bad: true })
}

function hclFacts(body, facts) {
  const walk = (b) => {
    for (const a of b.attrs) {
      if (a.name === 'provider' && a.value.traversal) facts.used.add(a.value.traversal[0])
    }
    for (const k of b.blocks) {
      if (TYPE_BLOCKS.has(k.type) && k.labels[0]) facts.used.add(typePrefix(k.labels[0]))
      if (k.type === 'provider' && k.labels[0]) facts.used.add(k.labels[0])
      if (k.type === 'terraform') {
        for (const rp of k.body.blocks.filter((x) => x.type === 'required_providers')) {
          if (rp.body.blocks.length) facts.required.set('', [{ bad: true }])
          for (const a of rp.body.attrs) requiredEntry(a.name, a.value, facts)
        }
      }
      if (k.type === 'module') {
        const src = k.body.attrs.find((a) => a.name === 'source')?.value
        if (src) facts.sources.push(src.str ?? null)
        const map = k.body.attrs.find((a) => a.name === 'providers')?.value
        for (const [, v] of map?.object ?? []) if (v.traversal) facts.used.add(v.traversal[0])
      }
      walk(k.body)
    }
  }
  walk(body)
}

// JSON values as the HCL expression form `requiredEntry` reads.
const jsonValue = (v) =>
  typeof v === 'string' ? { str: v } : isObj(v) ? { object: v.entries.map(([k, x]) => [k, jsonValue(x)]) } : { other: true }

function jsonFacts(root, facts) {
  const walk = (v) => {
    for (const o of objects(v)) {
      for (const [k, child] of o.entries) {
        if (k === 'provider' && typeof child === 'string') facts.used.add(refRoot(child))
        if (TYPE_BLOCKS.has(k)) for (const t of objects(child)) for (const [type] of t.entries) if (type !== '//') facts.used.add(typePrefix(type))
        walk(Array.isArray(child) ? child : [child])
      }
    }
  }
  walk(root)
  for (const [type, v] of root.entries) {
    for (const o of objects(v)) {
      if (type === 'provider') for (const [name] of o.entries) if (name !== '//') facts.used.add(name)
      if (type === 'terraform') {
        for (const [k, rp] of o.entries) {
          if (k !== 'required_providers') continue
          for (const r of objects(rp)) {
            for (const [name, val] of r.entries) if (name !== '//') requiredEntry(name, jsonValue(val), facts)
          }
        }
      }
      if (type === 'module') {
        for (const [, bodies] of o.entries) {
          for (const b of objects(bodies)) {
            for (const [k, val] of b.entries) {
              if (k === 'source') facts.sources.push(typeof val === 'string' && !/[$%]\{/.test(val) ? val : null)
              if (k === 'providers') for (const r of objects(val)) for (const [, ref] of r.entries) {
                if (typeof ref === 'string') facts.used.add(refRoot(ref))
              }
            }
          }
        }
      }
    }
  }
}

/**
 * Every provider address the config in `workDir` can pull in.
 * @param {string} workDir
 * @returns {{addresses: {addr: string, allowed: boolean, label: string}[], remote: string[], unchecked: string[]}}
 */
export function providerAddresses(workDir) {
  const root = path.resolve(workDir)
  const addresses = new Map()
  const remote = []
  const unchecked = []
  const visited = new Set()
  let files = 0
  let manifest
  const label = (p) => path.relative(root, p) || '.'
  const bad = (p, kind) => unchecked.push(`${label(p)}:${kind}`)
  const add = (raw) => {
    const n = normaliseSource(raw)
    if (!addresses.has(n.addr)) addresses.set(n.addr, n)
  }

  // A remote module counts as present only when Terraform's manifest lists it
  // and every listed dir exists inside `.terraform/modules` (it is then
  // scanned with `.terraform/modules`); a dir elsewhere would not be scanned.
  const downloaded = path.join(root, '.terraform', 'modules')
  const inDownloaded = (dir) => {
    try {
      const rel = path.relative(fs.realpathSync(downloaded), fs.realpathSync(path.resolve(root, dir)))
      return rel !== '' && rel !== '..' && !rel.startsWith(`..${path.sep}`) && !path.isAbsolute(rel)
    } catch {
      return false
    }
  }
  const remoteKnown = (src) => {
    if (manifest === undefined) {
      const file = path.join(downloaded, 'modules.json')
      try {
        manifest = JSON.parse(fs.readFileSync(file, 'utf8')).Modules
        if (!Array.isArray(manifest)) throw new Error('modules.json')
      } catch (e) {
        if (e.code !== 'ENOENT') bad(file, 'unparsed')
        manifest = []
      }
    }
    const listed = manifest.filter((m) => m?.Source === src || m?.Source === `${DEFAULT_HOST}/${src}`)
    return listed.length > 0 && listed.every((m) => typeof m.Dir === 'string' && inDownloaded(m.Dir))
  }

  const scanModule = (dir, depth) => {
    if (depth > MAX_DEPTH) return bad(dir, 'scan-depth-limit')
    let real
    let entries
    try {
      real = fs.realpathSync(dir)
      if (visited.has(real)) return
      visited.add(real)
      entries = fs.readdirSync(dir, { withFileTypes: true })
    } catch {
      return bad(dir, 'unreadable')
    }
    const facts = newFacts()
    for (const e of entries) {
      const isJson = e.name.endsWith('.tf.json')
      if (e.isDirectory() || (!isJson && !e.name.endsWith('.tf'))) continue
      if (++files > MAX_FILES) return bad(dir, 'scan-file-limit')
      const p = path.join(dir, e.name)
      let text
      try {
        text = fs.readFileSync(p, 'utf8')
      } catch {
        bad(p, 'unreadable')
        continue
      }
      for (const m of text.matchAll(PROVIDER_FUNCTION)) facts.used.add(m[1])
      let parsed = null
      try {
        parsed = isJson ? parseJsonEntries(text) : parseHclBody(text)
      } catch {
        parsed = null
      }
      if (!parsed || (isJson && !isObj(parsed))) {
        bad(p, 'unparsed')
        continue
      }
      if (isJson) jsonFacts(parsed, facts)
      else hclFacts(parsed, facts)
    }
    for (const r of [...facts.required.values()].flat()) {
      if (r.bad) bad(dir, 'unparsed')
      else add(r.source)
    }
    for (const name of facts.used) {
      if (!facts.required.has(name)) add(name === 'terraform' ? BUILTIN : name)
    }
    for (const src of facts.sources) {
      if (src === null) bad(dir, 'unparsed')
      else if (LOCAL_SOURCE_PREFIXES.some((p) => src.startsWith(p))) {
        scanModule(path.resolve(dir, src.replaceAll('\\', '/')), depth + 1)
      } else if (!remoteKnown(src)) remote.push(`unknown (remote module ${src})`)
    }
  }

  // Every dir under `.terraform/modules` is a module of its own.
  const walked = new Set()
  const walkDownloaded = (dir, depth) => {
    if (depth > MAX_DEPTH) return bad(dir, 'scan-depth-limit')
    let entries
    try {
      const real = fs.realpathSync(dir)
      if (walked.has(real)) return
      walked.add(real)
      entries = fs.readdirSync(dir, { withFileTypes: true })
    } catch {
      return bad(dir, 'unreadable')
    }
    scanModule(dir, depth)
    for (const e of entries) {
      const p = path.join(dir, e.name)
      let isDir = e.isDirectory()
      if (e.isSymbolicLink()) {
        try {
          isDir = fs.statSync(p).isDirectory()
        } catch {
          bad(p, 'unreadable')
        }
      }
      if (isDir) walkDownloaded(p, depth + 1)
    }
  }

  scanModule(root, 0)
  if (fs.existsSync(downloaded)) walkDownloaded(downloaded, 0)

  const lock = path.join(root, '.terraform.lock.hcl')
  let text = null
  try {
    text = fs.readFileSync(lock, 'utf8')
  } catch (e) {
    if (e.code !== 'ENOENT') bad(lock, 'unreadable')
  }
  if (text !== null) {
    const body = parseHclBody(text)
    if (!body) bad(lock, 'unparsed')
    for (const b of body?.blocks ?? []) if (b.type === 'provider' && b.labels[0]) add(b.labels[0])
  }
  return { addresses: [...addresses.values()], remote, unchecked }
}

const capped = (list) => [...new Set(list)].slice(0, MAX_ITEMS)

/**
 * Providers outside the allowlist, and what could not be checked, for one
 * terraform call.
 * @param {string} cwd the dir the app runs terraform in
 * @param {string[]} argv terraform's argv (`-chdir` is honoured)
 * @param {{home?: string, appData?: string, platform?: string, env?: Record<string, string|undefined>}} [host]
 * @returns {{providers: string[], unchecked: string[]}}
 */
export function scanTerraformProviders(cwd, argv, host = {}) {
  const env = host.env ?? process.env
  const h = {
    home: host.home ?? os.homedir(),
    appData: host.appData ?? env.APPDATA,
    platform: host.platform ?? process.platform,
    env,
  }
  const workDir = terraformWorkDir(argv, cwd)
  const config = providerAddresses(workDir)
  const install = localInstallItems([...new Set([workDir, path.resolve(cwd)])], workDir, h)
  return {
    providers: capped([
      ...config.addresses.filter((a) => !a.allowed).map((a) => a.label),
      ...config.remote,
      ...install.providers,
    ]),
    unchecked: capped([...config.unchecked, ...install.unchecked]),
  }
}
