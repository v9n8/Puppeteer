#!/usr/bin/env node
// AI-trace check run by the APP (TU-05 ship dialog) on a commit message or a PR
// title / body before it commits or creates the PR. Same detector as the
// per-run git hooks (`ai-trace.mjs`), so runs and the dialog agree. Input is one
// JSON object on stdin (text is never put on argv):
//
//   {"op":"find","texts":{"<key>":"<text>",...}} -> {"hits":{"<key>":[{"line":n,"text":s}]}}
//   {"op":"strip","text":"<text>"}               -> {"text":s,"removed":[...],"subjectTrace":s|null}
//
// Prints one JSON line and exits 0. Bad input exits 2 with no output; the app
// treats any non-zero exit, a timeout or output it cannot parse as a failed
// check and refuses (fail-closed).

import { pathToFileURL } from 'node:url'
import { findAiTraces, stripAiTraces } from './ai-trace.mjs'

/**
 * The answer for one request, or null when the request is malformed.
 * @param {unknown} req
 */
export function handle(req) {
  if (!req || typeof req !== 'object' || Array.isArray(req)) return null
  if (req.op === 'find') {
    const texts = req.texts
    if (!texts || typeof texts !== 'object' || Array.isArray(texts)) return null
    const hits = {}
    for (const [key, text] of Object.entries(texts)) {
      if (typeof text !== 'string') return null
      hits[key] = findAiTraces(text)
    }
    return { hits }
  }
  if (req.op === 'strip') {
    if (typeof req.text !== 'string') return null
    return stripAiTraces(req.text)
  }
  return null
}

async function readStdin() {
  const chunks = []
  for await (const chunk of process.stdin) chunks.push(chunk)
  return Buffer.concat(chunks).toString('utf8')
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  let out = null
  try {
    out = handle(JSON.parse(await readStdin()))
  } catch {
    out = null
  }
  if (!out) {
    process.stderr.write('usage: echo \'{"op":"find","texts":{...}}\' | ai-trace-cli.mjs\n')
    process.exit(2)
  }
  process.stdout.write(`${JSON.stringify(out)}\n`)
}
