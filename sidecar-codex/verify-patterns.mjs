// Verify before done, shared by both engines: the reminder an agent gets when its
// turn changed files and ran no check, and the commands that count as a check or
// as a write. sidecar/verify-patterns.mjs and sidecar-codex/verify-patterns.mjs
// are byte-identical twins (sidecar-codex/test-verify-round.mjs compares them):
// each sidecar may be started from a path of its own, so neither imports the
// other's folder.
export const VERIFY_REASON = "Before finishing, run the project's tests or checks for the files you changed and report the result. If none apply, say why."
// A heuristic, not a parser: a missed command costs one extra round, a false
// match one missed reminder.
export const CHECK_COMMANDS = [
  /\b(pnpm|npm|yarn|bun)\s+(run\s+)?(test|lint|build|check|typecheck)\b/,
  /\bcargo\s+(test|check|build|clippy|nextest)\b/,
  /\bnode\s+(--test\b|\S*test\S*\.[cm]?js\b)/,
  /\b(pytest|vitest|jest|tsc|eslint|ruff|mypy)\b/,
  /\bpython3?\s+-m\s+(pytest|unittest)\b/,
  /\bgo\s+(test|vet|build)\b/,
  // As a command, not a word in a message (`git commit -m "make it work"`).
  /(^|[;&|(]\s*)(make|gradle|\.\/gradlew|mvn)\b/,
]
export const WRITE_COMMANDS = [
  // A redirect to a file (not `2>&1`, `>/dev/null`, `=>` or `->`).
  /(?<![0-9&=-])>>?\s*(?!&|\/dev\/null)[^\s|&;]/,
  /\b(sed|perl)\s+(-\S+\s+)*-i/,
  /\b(tee|rm|mv|cp|touch|mkdir|truncate|patch)\b/,
  /\bgit\s+(apply|checkout|restore|rm|mv)\b/,
]
