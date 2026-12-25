// Functions copied by hand between the two sidecars (they ship as separate
// packages, so they cannot share a module). A fix in one copy and not the
// other makes the two engines behave differently, so each pair must stay
// byte-identical. A function that is gone (renamed or removed) also fails, so
// the check never passes by finding nothing.
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { dirname, join } from 'node:path'

const here = dirname(fileURLToPath(import.meta.url))
const failures = []

const TWINS = [
  { name: 'enumOptions', claude: 'sidecar/elicitation.mjs', codex: 'sidecar-codex/mcp-elicitation.mjs' },
  { name: 'elicitationQuestions', claude: 'sidecar/elicitation.mjs', codex: 'sidecar-codex/mcp-elicitation.mjs' },
  { name: 'splitPicks', claude: 'sidecar/elicitation.mjs', codex: 'sidecar-codex/mcp-elicitation.mjs' },
  { name: 'coerceElicitationAnswer', claude: 'sidecar/elicitation.mjs', codex: 'sidecar-codex/mcp-elicitation.mjs' },
  { name: 'elicitationContentFromAnswers', claude: 'sidecar/elicitation.mjs', codex: 'sidecar-codex/mcp-elicitation.mjs' },
  { name: 'mcpToolKeyPart', claude: 'sidecar/elicitation.mjs', codex: 'sidecar-codex/mcp-elicitation.mjs' },
  { name: 'additionalDirectoriesFrom', claude: 'sidecar/run-dirs.mjs', codex: 'sidecar-codex/codex-config.mjs' },
  { name: 'lastBytes', claude: 'sidecar/task-output-tail.mjs', codex: 'sidecar-codex/command-output.mjs' },
  { name: 'orphanTeardown', claude: 'sidecar/main.mjs', codex: 'sidecar-codex/main.mjs' },
]

// From the `function name(` line to the first `}` at column 0. A Windows
// checkout has CRLF endings, so they are normalised before the split.
const body = (file, name) => {
  const lines = readFileSync(join(here, '..', file), 'utf8').replaceAll('\r\n', '\n').split('\n')
  const start = lines.findIndex((l) => new RegExp(`^(export )?(async )?function ${name}\\(`).test(l))
  if (start < 0) return { error: `${name}: not found in ${file}` }
  const end = lines.findIndex((l, i) => i > start && l === '}')
  if (end < 0) return { error: `${name}: no closing \`}\` at column 0 in ${file}` }
  return { text: lines.slice(start, end + 1).join('\n') }
}

for (const { name, claude, codex } of TWINS) {
  const a = body(claude, name)
  const b = body(codex, name)
  for (const { error } of [a, b]) if (error) failures.push(error)
  if (a.text && b.text && a.text !== b.text) failures.push(`${name}: differs between ${claude} and ${codex}`)
}

console.log(JSON.stringify({ failures, pass: failures.length === 0 }))
process.exit(failures.length ? 1 : 0)
