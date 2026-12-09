// Where terraform may take a provider binary from other than the registry,
// for the provider scan (`terraform-providers.mjs`):
//
// - CLI config files with a `provider_installation` block naming anything but
//   `direct` (`dev_overrides`, `filesystem_mirror`, `network_mirror`): such a
//   source can serve any binary under a `hashicorp/*` name;
// - implied local mirror dirs, which Terraform reads with no flag;
// - `.terraform/providers` entries that are not the layout `terraform init`
//   writes, name a provider outside the allowlist, or are symlinks other than
//   the plugin cache's. The binaries themselves are not verified.
//
// File contents are never echoed: a CLI config also holds credentials. Labels
// are file labels and block names only.

import fs from 'node:fs'
import path from 'node:path'
import { parseHclBody } from './terraform-hcl.mjs'
import { normaliseSource } from './terraform-providers.mjs'
import { parseJsonEntries } from './terraform-scan.mjs'

const isObj = (o) => o !== null && typeof o === 'object' && Array.isArray(o.entries)
const objects = (v) => (Array.isArray(v) ? v : [v]).filter(isObj)
const missing = (e) => e.code === 'ENOENT' || e.code === 'ENOTDIR'

// `[file, label]` of every CLI config file Terraform reads on `host`.
function cliConfigFiles(roots, host, out) {
  const files = []
  const tfrcs = (dir, label, sep) => {
    try {
      for (const n of fs.readdirSync(dir)) if (n.endsWith('.tfrc')) files.push([path.join(dir, n), `${label}${sep}${n}`])
    } catch (e) {
      if (!missing(e)) out.unchecked.push(`${label}:unreadable`)
    }
  }
  if (host.platform === 'win32') {
    if (host.appData) {
      files.push([path.join(host.appData, 'terraform.rc'), '%APPDATA%\\terraform.rc'])
      tfrcs(path.join(host.appData, 'terraform.d'), '%APPDATA%\\terraform.d', '\\')
    }
  } else if (host.home) {
    files.push([path.join(host.home, '.terraformrc'), '~/.terraformrc'])
    tfrcs(path.join(host.home, '.terraform.d'), '~/.terraform.d', '/')
  }
  for (const root of roots) {
    for (const n of ['.terraformrc', 'terraform.rc']) files.push([path.join(root, n), `./${n}`])
  }
  return files
}

// `plugin_cache_dir` may name env vars (`$HOME/.terraform.d/plugin-cache`).
const expandEnv = (s, host) =>
  s.replace(/\$\{(\w+)\}|\$(\w+)/g, (_, a, b) => host.env[a ?? b] ?? ((a ?? b) === 'HOME' ? host.home : '') ?? '')

// Adds the overrides of one CLI config file to `out`; returns its
// `plugin_cache_dir` (or null).
function readCliConfig(file, label, host, out) {
  let text
  try {
    text = fs.readFileSync(file, 'utf8')
  } catch (e) {
    if (!missing(e) && e.code !== 'EISDIR') out.unchecked.push(`${label}:unreadable`)
    return null
  }
  // Fast path: an ordinary file (credentials only) never asks.
  if (!/provider_installation|plugin_cache_dir|\\[uU]/.test(text)) return null
  const overrides = []
  let cache = null
  const install = (methods) => {
    for (const k of methods) if (k !== 'direct') overrides.push(k)
  }
  if (text.replace(/^\ufeff/, '').trimStart().startsWith('{')) {
    let root
    try {
      root = parseJsonEntries(text)
    } catch {
      root = null
    }
    if (!isObj(root)) {
      out.unchecked.push(`${label}:unparsed`)
      return null
    }
    for (const [k, v] of root.entries) {
      if (k === 'plugin_cache_dir' && typeof v === 'string') cache = v
      if (k === 'provider_installation') install(objects(v).flatMap((o) => o.entries.map(([n]) => n)))
    }
  } else {
    const body = parseHclBody(text, { hcl1: true })
    if (!body) {
      out.unchecked.push(`${label}:unparsed`)
      return null
    }
    for (const a of body.attrs) {
      if (a.name === 'plugin_cache_dir' && a.value.str !== undefined) cache = a.value.str
      // Not a form Terraform documents: ask rather than guess.
      if (a.name === 'provider_installation') overrides.push(a.name)
    }
    for (const b of body.blocks) {
      if (b.type === 'provider_installation') install([...b.body.blocks.map((x) => x.type), ...b.body.attrs.map((x) => x.name)])
    }
  }
  for (const k of new Set(overrides)) out.providers.push(`${k} in ${label}`)
  return cache === null ? null : expandEnv(cache, host)
}

// `[dir, label]` of the implied local mirrors Terraform reads on `host`.
function impliedMirrors(roots, host) {
  const dirs = roots.map((r) => [path.join(r, 'terraform.d', 'plugins'), './terraform.d/plugins'])
  if (host.platform === 'win32') {
    if (host.appData) {
      dirs.push([path.join(host.appData, 'terraform.d', 'plugins'), '%APPDATA%\\terraform.d\\plugins'])
      dirs.push([path.join(host.appData, 'HashiCorp', 'Terraform', 'plugins'), '%APPDATA%\\HashiCorp\\Terraform\\plugins'])
    }
    return dirs
  }
  if (host.home) dirs.push([path.join(host.home, '.terraform.d', 'plugins'), '~/.terraform.d/plugins'])
  if (host.platform === 'darwin') {
    const sub = 'Application Support/io.terraform/plugins'
    if (host.home) dirs.push([path.join(host.home, 'Library', sub), `~/Library/${sub}`])
    dirs.push([`/Library/${sub}`, `/Library/${sub}`])
  } else {
    const data = host.env.XDG_DATA_HOME || (host.home && path.join(host.home, '.local', 'share'))
    if (data) dirs.push([path.join(data, 'terraform', 'plugins'), path.join(data, 'terraform', 'plugins')])
    for (const d of (host.env.XDG_DATA_DIRS || '/usr/local/share:/usr/share').split(':').filter(Boolean)) {
      dirs.push([path.join(d, 'terraform', 'plugins'), path.join(d, 'terraform', 'plugins')])
    }
  }
  return dirs
}

// `.terraform/providers/<host>/<ns>/<type>/<version>/<os_arch>`.
function installedProviders(workDir, cacheDir, out) {
  const base = path.join(workDir, '.terraform', 'providers')
  let cacheReal = null
  try {
    cacheReal = cacheDir && fs.realpathSync(path.resolve(workDir, cacheDir))
  } catch {
    cacheReal = null
  }
  const list = (dir, rel) => {
    try {
      return fs.readdirSync(dir, { withFileTypes: true })
    } catch (e) {
      if (!missing(e)) out.unchecked.push(`${rel}:unreadable`)
      return []
    }
  }
  try {
    if (fs.lstatSync(base).isSymbolicLink()) return out.providers.push('symlink .terraform/providers')
  } catch (e) {
    if (!missing(e)) out.unchecked.push('.terraform/providers:unreadable')
    return
  }
  const walk = (dir, parts) => {
    for (const e of list(dir, ['.terraform/providers', ...parts].join('/'))) {
      const p = path.join(dir, e.name)
      const at = [...parts, e.name]
      const rel = ['.terraform/providers', ...at].join('/')
      if (at.length === 5) {
        if (e.isSymbolicLink()) {
          let real = null
          try {
            real = fs.realpathSync(p)
          } catch {
            real = null
          }
          if (!cacheReal || real !== path.join(cacheReal, ...at)) out.providers.push(`symlink ${rel}`)
        } else if (!e.isDirectory()) out.providers.push(`unexpected ${rel}`)
        continue
      }
      if (e.isSymbolicLink()) {
        out.providers.push(`symlink ${rel}`)
        continue
      }
      if (!e.isDirectory()) {
        out.providers.push(`unexpected ${rel}`)
        continue
      }
      if (at.length === 3) {
        const n = normaliseSource(at.join('/'))
        if (!n.allowed) {
          out.providers.push(`${n.label} (installed)`)
          continue
        }
      }
      walk(p, at)
    }
  }
  walk(base, [])
}

/**
 * Local provider sources for one terraform call.
 * @param {string[]} roots the work dir and the dir terraform starts in
 * @param {string} workDir
 * @param {{home?: string, appData?: string, platform: string, env: Record<string, string|undefined>}} host
 * @returns {{providers: string[], unchecked: string[]}}
 */
export function localInstallItems(roots, workDir, host) {
  const out = { providers: [], unchecked: [] }
  let cache = null
  for (const [file, label] of cliConfigFiles(roots, host, out)) {
    cache = readCliConfig(file, label, host, out) ?? cache
  }
  for (const [dir, label] of impliedMirrors(roots, host)) {
    try {
      if (fs.readdirSync(dir).length) out.providers.push(`local plugin dir ${label}`)
    } catch (e) {
      if (!missing(e)) out.unchecked.push(`${label}:unreadable`)
    }
  }
  installedProviders(workDir, cache, out)
  return out
}
