#!/usr/bin/env node
/**
 * Pick the "What's new" entry of one release from src/lib/releases.json and check it
 * against the limits the app enforces when it reads the update manifest.
 *
 * Why this exists: the release workflow puts the entry into latest.json as
 * `puppeteer_notes`, so an installed app can show what an update brings before it
 * downloads it. A bad entry must never block a release, so the CLI turns any problem
 * into `null` plus a warning and still exits 0.
 *
 * Usage: node scripts/release-update-notes.mjs <releases.json> <tag> <out.json>
 *        (<tag> is vX.Y.Z; writes the notes object, or null, to <out.json>)
 */
import { readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

export const NOTES_LIMITS = { maxBytes: 65536, maxItems: 50, maxText: 500 }
const KINDS = ['added', 'improved', 'changed', 'fixed']
const DATE = /^\d{4}-\d{2}-\d{2}$/

const text = (value, what) => {
  const s = typeof value === 'string' ? value.trim() : ''
  const len = [...s].length
  if (len < 1 || len > NOTES_LIMITS.maxText) throw new Error(`${what} must be 1-${NOTES_LIMITS.maxText} characters`)
  return s
}

/** The notes object of `version` (no leading v): `{ date, items }`. Throws with the reason when there is none. */
export function notesForVersion(releases, version) {
  if (!Array.isArray(releases)) throw new Error('releases.json is not a list')
  const entry = releases.find((r) => r && r.version === version)
  if (!entry) throw new Error(`releases.json has no entry for version ${version}`)
  if (typeof entry.date !== 'string' || !DATE.test(entry.date)) throw new Error('the entry date is not YYYY-MM-DD')
  if (!Array.isArray(entry.items) || entry.items.length < 1 || entry.items.length > NOTES_LIMITS.maxItems) {
    throw new Error(`the entry must have 1-${NOTES_LIMITS.maxItems} items`)
  }
  const items = entry.items.map((it, i) => {
    if (!it || !KINDS.includes(it.kind)) throw new Error(`item ${i + 1} has an unknown kind`)
    return { kind: it.kind, en: text(it.en, `item ${i + 1} en`), vi: text(it.vi, `item ${i + 1} vi`) }
  })
  const notes = { date: entry.date, items }
  if (Buffer.byteLength(JSON.stringify(notes), 'utf8') > NOTES_LIMITS.maxBytes) {
    throw new Error(`the notes are over ${NOTES_LIMITS.maxBytes} bytes`)
  }
  return notes
}

// realpath on both sides: import.meta.url is already resolved, argv[1] may not be.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const args = process.argv.slice(2)
  if (args.length !== 3) {
    console.error('Usage: node scripts/release-update-notes.mjs <releases.json> <tag> <out.json>')
    process.exit(2)
  }
  const [releasesPath, tag, outPath] = args
  let notes = null
  try {
    notes = notesForVersion(JSON.parse(readFileSync(releasesPath, 'utf8')), tag.replace(/^v/, ''))
  } catch (e) {
    console.log(`::warning::latest.json gets no puppeteer_notes: ${e instanceof Error ? e.message : e}`)
  }
  writeFileSync(outPath, JSON.stringify(notes))
}
