#!/usr/bin/env node
/**
 * Write CHANGELOG.md at the repo root from src/lib/releases.json.
 *
 * Why this exists: the release notes live once, in the JSON the app bundles for its
 * "What's new" card and toast. The Markdown copy is for reading on GitHub (the README
 * links it), so it is generated rather than written by hand and cannot drift: the
 * whatsNew test fails when CHANGELOG.md differs from what this script would write.
 *
 * Kind labels come from the app's own i18n (whatsNew.kind), so a heading reads the
 * same as the badge in Settings › About.
 *
 * Usage: node scripts/gen-changelog.mjs           (writes CHANGELOG.md)
 *        node scripts/gen-changelog.mjs --check   (exit 1 when it is out of date)
 */
import { readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'

export const CHANGELOG_PATH = fileURLToPath(new URL('../CHANGELOG.md', import.meta.url))

const readJson = (rel) => JSON.parse(readFileSync(new URL(rel, import.meta.url), 'utf8'))

const KIND_ORDER = ['added', 'improved', 'changed', 'fixed']

/** The whole CHANGELOG.md text for the given releases (newest first, as in the JSON). */
export function renderChangelog(releases) {
  const en = readJson('../src/i18n/locales/en/whatsNew.json').kind
  const vi = readJson('../src/i18n/locales/vi/whatsNew.json').kind
  const out = [
    '# Changelog',
    '',
    '<!-- Generated from src/lib/releases.json by scripts/gen-changelog.mjs. Do not edit by hand. -->',
    '',
    'What changed in each Puppeteer release, newest first. Each line is in English, with the Vietnamese below it.',
    '',
    'Những gì thay đổi qua từng bản Puppeteer, bản mới nhất ở trên. Mỗi dòng có tiếng Anh, tiếng Việt ở ngay bên dưới.',
  ]
  for (const r of releases) {
    out.push('', r.version ? `## ${r.version} — ${r.date}` : '## Next release · Bản sắp phát hành')
    for (const kind of KIND_ORDER) {
      const items = r.items.filter((i) => i.kind === kind)
      if (!items.length) continue
      out.push('', `### ${en[kind]} · ${vi[kind]}`, '')
      for (const i of items) out.push(`- ${i.en}`, `  - ${i.vi}`)
    }
  }
  return out.join('\n') + '\n'
}

// realpath on both sides: import.meta.url is already resolved, argv[1] may not be.
if (process.argv[1] && realpathSync(process.argv[1]) === fileURLToPath(import.meta.url)) {
  const text = renderChangelog(readJson('../src/lib/releases.json'))
  if (process.argv.includes('--check')) {
    let current = ''
    try {
      current = readFileSync(CHANGELOG_PATH, 'utf8')
    } catch (e) {
      if (e.code !== 'ENOENT') throw e
    }
    if (current !== text) {
      console.error('CHANGELOG.md is out of date: run node scripts/gen-changelog.mjs')
      process.exit(1)
    }
  } else {
    writeFileSync(CHANGELOG_PATH, text)
    console.log(`wrote ${CHANGELOG_PATH}`)
  }
}
