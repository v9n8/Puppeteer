// Puppeteer's Codex prompts live in `$CODEX_HOME/prompts` or `<cwd>/.codex/prompts`.
// The sidecar expands `/name args` before turn/start; app-server receives the
// resulting text. Imports may opt into Claude's argument syntax in front matter.
import { constants } from 'node:fs'
import { open, readdir, realpath, stat } from 'node:fs/promises'
import { join, sep } from 'node:path'

// A prompt is a short text; anything bigger is not one.
export const MAX_PROMPT_BYTES = 64 * 1024

// One pass over the text, so `$$1` gives a literal `$1`. Anything not listed
// (`$FOO`, `$0`, `$10`) stays as is.
export const EXPANSION_RULES = [
  { pattern: '\\$\\$', value: () => '$', usesArgs: false },
  { pattern: '\\$ARGUMENTS', value: (args) => args.join(' '), usesArgs: true },
  ...Array.from({ length: 9 }, (_, i) => ({ pattern: `\\$${i + 1}(?!\\d)`, value: (args) => args[i] ?? '', usesArgs: true })),
]
const PLACEHOLDER = new RegExp(EXPANSION_RULES.map((r) => `(${r.pattern})`).join('|'), 'g')

// A prompt name as typed after `/`.
const NAME = /^[A-Za-z0-9][\w.:-]*$/

/** `/name rest` at the start of the (trimmed) text, else null. */
export function matchPromptCall(text) {
  const m = /^\/([A-Za-z0-9][\w.:-]*)(?:\s+([\s\S]*))?$/.exec(String(text ?? '').trim())
  return m ? { name: m[1], rest: (m[2] ?? '').trim() } : null
}

/** Whitespace-separated arguments; a "double quoted" run stays one (quotes removed). */
export function splitArgs(rest) {
  return [...String(rest ?? '').matchAll(/"([^"]*)"|(\S+)/g)].map((m) => m[1] ?? m[2])
}

/** Claude uses shell-style quoting for indexed arguments, without shell expansion. */
function splitClaudeArgs(rest) {
  const tokens = /(?:"(?:\\.|[^"\\])*"|'[^']*'|\\.|[^\s'"\\])+/g
  return [...rest.matchAll(tokens)].map(([token]) => token.replace(/"((?:\\.|[^"\\])*)"|'([^']*)'|\\(.)/g,
    (_, double, single, escaped) => double !== undefined ? double.replace(/\\(["\\])/g, '$1') : (single ?? escaped)))
}

function expandClaudePrompt(body, rest) {
  const args = splitClaudeArgs(rest)
  // A single backslash escapes an argument placeholder. Argument text itself
  // is inserted in this pass without being expanded again.
  const placeholders = /((?<!\\)\\)?(\$ARGUMENTS\[(\d+)\]|\$ARGUMENTS(?![\w\[])|\$(\d+)\b)/g
  let usedArgs = false
  const text = body.replace(placeholders, (_, escape, token, bracketIndex, index) => {
    if (escape) return token
    const value = token === '$ARGUMENTS' ? rest : args[Number(bracketIndex ?? index)]
    if (value === undefined) return token
    usedArgs = true
    return value
  })
  return !usedArgs && rest ? `${text.trimEnd()}\n\nARGUMENTS: ${rest}` : text
}

/** Expand a Puppeteer prompt using its argument syntax. */
export function expandPrompt(body, rest, argumentStyle) {
  if (argumentStyle === 'claude') return expandClaudePrompt(body, rest)
  const args = splitArgs(rest)
  let usedArgs = false
  const text = body.replace(PLACEHOLDER, (...groups) => {
    const rule = EXPANSION_RULES[groups.slice(1, EXPANSION_RULES.length + 1).findIndex((g) => g !== undefined)]
    if (rule.usesArgs) usedArgs = true
    return rule.value(args)
  })
  return !usedArgs && rest ? `${text} ${rest}` : text
}

const unquote = (v) => v.trim().replace(/^(["'])(.*)\1$/, '$2')

/** `{ body, description, argumentHint }`; throws on a front matter block with no closing `---`. */
export function parsePromptFile(text) {
  const src = String(text).replace(/^﻿/, '')
  const lines = src.split(/\r?\n/)
  if (lines[0].trim() !== '---') return { body: src, description: undefined, argumentHint: undefined }
  const end = lines.findIndex((l, i) => i > 0 && l.trim() === '---')
  if (end < 0) throw new Error('invalid front matter (no closing ---)')
  const fields = {}
  for (const line of lines.slice(1, end)) {
    const m = /^([\w-]+)\s*:\s*(.*)$/.exec(line)
    if (m) fields[m[1]] = unquote(m[2])
  }
  return {
    body: lines.slice(end + 1).join('\n'),
    description: fields.description || undefined,
    argumentHint: fields['argument-hint'] || undefined,
    ...(fields['argument-style'] === 'claude' ? { argumentStyle: 'claude' } : {}),
  }
}

// O_NONBLOCK: a file swapped for a FIFO after the stat does not block the open.
// O_NOFOLLOW: nor does one swapped for a symlink. Neither exists on Windows.
const OPEN_FLAGS = constants.O_RDONLY | (constants.O_NONBLOCK ?? 0) | (constants.O_NOFOLLOW ?? 0)

const isInside = (root, path) => path.startsWith(root.endsWith(sep) ? root : root + sep)

/**
 * The text of an open file. Throws when the handle is not a regular file or
 * holds more than `cap` bytes; reads at most `cap + 1` bytes whatever the
 * size said, so a file that grows (or never ends) is not read in full.
 */
export async function readCapped(handle, cap = MAX_PROMPT_BYTES) {
  const st = await handle.stat()
  if (!st.isFile()) throw new Error('not a regular file')
  if (st.size > cap) throw new Error(`over ${cap} bytes`)
  const buf = Buffer.alloc(cap + 1)
  let n = 0
  while (n < buf.length) {
    const { bytesRead } = await handle.read(buf, n, buf.length - n, n)
    if (bytesRead === 0) break
    n += bytesRead
  }
  if (n > cap) throw new Error(`over ${cap} bytes`)
  return buf.toString('utf8', 0, n)
}

/**
 * `[{ name, source, description, argumentHint, body }]` from each
 * `{ dir, root?, source }` (`*.md`, not recursive, name = file stem). A later
 * dir overrides a same-named prompt of an earlier one, with a warning naming
 * both dirs (a repo can shadow the user's own prompt). A missing dir is no
 * prompts. A dir given a `root` (repo content, untrusted) that resolves
 * outside it, like a symlinked `.codex/prompts`, is skipped with a warning;
 * a dir with no root (the user's own, often symlinked by a dotfile manager)
 * may live anywhere. An entry is skipped
 * (warned by name only) when it is not a regular file, resolves outside its
 * dir, is over MAX_PROMPT_BYTES, is unreadable or has bad front matter. The
 * type is checked with stat before any open, so a FIFO or device never blocks.
 * A hard link passes: it can only be made by someone who can already read the
 * target, and git does not store one.
 */
export async function readPromptDirs(dirs, warn) {
  const byName = new Map()
  const seenDirs = new Set()
  const dirOf = new Map() // prompt name → the dir it was read from
  for (const { dir, root, source, masksEarlier } of dirs) {
    let files, realDir
    try {
      files = await readdir(dir, { withFileTypes: true })
      realDir = await realpath(dir)
      if (root && !isInside(await realpath(root), realDir)) { warn(`prompts in ${dir} skipped: the folder points outside ${root}`); continue }
    } catch (e) {
      if (e?.code !== 'ENOENT' && e?.code !== 'ENOTDIR') warn(`prompts in ${dir} not read: ${e.message}`)
      continue
    }
    if (seenDirs.has(realDir)) continue
    seenDirs.add(realDir)
    for (const f of files) {
      if (!f.name.endsWith('.md')) continue
      const name = f.name.slice(0, -3)
      if (masksEarlier) byName.delete(name)
      if (f.isDirectory()) continue
      const file = join(dir, f.name)
      if (!NAME.test(name)) { warn(`prompt ${file} skipped: its name cannot be typed after /`); continue }
      try {
        const real = await realpath(file)
        if (!isInside(realDir, real)) { warn(`prompt ${file} skipped: it points outside its folder`); continue }
        if (!(await stat(real)).isFile()) { warn(`prompt ${file} skipped: not a regular file`); continue }
        const handle = await open(real, OPEN_FLAGS)
        let text
        try { text = await readCapped(handle) } finally { await handle.close() }
        const prompt = { name, source, ...parsePromptFile(text) }
        const prevDir = dirOf.get(name)
        if (prevDir && prevDir !== dir) warn(`prompt /${name} in ${dir} overrides the one in ${prevDir}`)
        byName.set(name, prompt)
        dirOf.set(name, dir)
      } catch (e) {
        warn(`prompt ${file} skipped: ${e.message}`)
      }
    }
  }
  return [...byName.values()]
}
