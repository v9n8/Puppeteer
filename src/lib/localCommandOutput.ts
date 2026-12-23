// Output of a local slash command sent as a prompt (`/usage`, `/model`): the
// CLI answers with a synthetic assistant message that carries
// `local_command_run` and/or `local_command_source` beside its text. It is not
// the model's answer, so lib/streamEvents draws it as a command mark. Kept free
// of Vue / DOM / `@/` imports so it can be unit-tested with `node --test`.

const TAG_RE = /<local-command-(stdout|stderr)>([\s\S]*?)<\/local-command-\1>/
const ANSI_RE = /\u001b\[[0-?]*[ -/]*[@-~]/g

/** The command's output text ('' when empty), or null when `e` is no local command answer. */
export function localCommandOutput(e: Record<string, unknown>): string | null {
  const source = typeof e.local_command_source === 'string' ? e.local_command_source : undefined
  if (e.local_command_run == null && source === undefined) return null
  // An empty tag is empty output, not a reason to fall back to the content.
  const raw = (source === undefined ? undefined : TAG_RE.exec(source)?.[2]) ?? contentText(e.message)
  // Leading spaces carry the columns (`  60%  …`): only blank lines go at the ends.
  return raw.replace(ANSI_RE, '').replace(/^(?:[ \t]*\r?\n)+/, '').trimEnd()
}

function contentText(message: unknown): string {
  const content = (message as { content?: unknown } | undefined)?.content
  if (!Array.isArray(content)) return ''
  return content
    .filter((b): b is { type: 'text'; text: unknown } => !!b && typeof b === 'object' && (b as { type?: unknown }).type === 'text')
    .map((b) => String(b.text ?? ''))
    .join('\n')
}
