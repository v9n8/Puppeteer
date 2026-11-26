// The images inside a tool result (a Read of a PNG, an MCP screenshot), lifted
// out of its text so the card can show them as pictures instead of a JSON blob
// holding the whole base64. Kept free of Vue / DOM / `@/` imports so it can be
// unit-tested with `node --test`.

/**
 * One image of a tool result: inline base64 (`data`, old logs and the phone's
 * live stream before CA-24) or a file in the run folder (`path`, relative to
 * `<runs>/<run_id>/`, written by the app since CA-24).
 */
export interface ToolResultImage {
  media_type: string
  data?: string
  path?: string
}

/** The image a tool result block carries, or null when it is not one we can show. */
function imageOf(block: unknown): ToolResultImage | null {
  if (!block || typeof block !== 'object') return null
  const b = block as Record<string, unknown>
  if (b.type !== 'image' || !b.source || typeof b.source !== 'object') return null
  const s = b.source as Record<string, unknown>
  if (typeof s.media_type !== 'string') return null
  if (s.type === 'base64' && typeof s.data === 'string') return { media_type: s.media_type, data: s.data }
  if (s.type === '_puppeteer_file' && typeof s.path === 'string') return { media_type: s.media_type, path: s.path }
  return null
}

/**
 * A tool result's `content` as display text plus its images. The text follows
 * the rules the card always used (a text block's text, any other block as JSON);
 * only the images are taken out.
 */
export function splitToolResult(content: unknown): { text: string; images: ToolResultImage[] } {
  const images: ToolResultImage[] = []
  if (typeof content === 'string') return { text: content, images }
  if (content == null) return { text: '', images }
  if (!Array.isArray(content)) return { text: JSON.stringify(content), images }
  const parts: string[] = []
  for (const c of content) {
    const img = imageOf(c)
    if (img) images.push(img)
    else if (c && typeof c === 'object' && 'text' in c) parts.push(String((c as { text: unknown }).text ?? ''))
    else parts.push(JSON.stringify(c))
  }
  return { text: parts.join('\n'), images }
}
