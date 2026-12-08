// Pure logic behind the Remote Controller's Note screens: a note's display
// title and its plain-text list preview. Tauri- and i18n-free so node:test can
// run it.

/** A note's display title: its own title, else the first content line. */
export function noteDisplayTitle(note: { title: string; content: string }): string {
  const title = note.title.trim()
  if (title) return title
  const line = note.content.split('\n').find((l) => l.trim()) ?? ''
  return line.replace(/^\s*(#{1,6}|[-*+]|>)\s+/, '').trim()
}

/** A one-paragraph plain preview of a note body (Markdown markers dropped). */
export function notePreview(content: string, max = 160): string {
  const flat = content
    .split('\n')
    .map((l) => l.replace(/^\s*(#{1,6}|[-*+]\s+\[[ xX]\]|[-*+]|>|\d+\.)\s+/, '').trim())
    .filter(Boolean)
    .join(' ')
    .replace(/[*_`]+/g, '')
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat
}

/** The list preview of a note: its body, minus the first line when that line
 * already serves as the title. */
export function noteListPreview(note: { title: string; content: string }, max = 160): string {
  if (note.title.trim()) return notePreview(note.content, max)
  const lines = note.content.split('\n')
  const first = lines.findIndex((l) => l.trim())
  return notePreview(first < 0 ? '' : lines.slice(first + 1).join('\n'), max)
}
