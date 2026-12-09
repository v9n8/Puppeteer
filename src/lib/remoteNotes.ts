// Pure logic behind the Remote Controller's Note screens: a note's display
// title and its plain-text list preview. Tauri- and i18n-free so node:test can
// run it.
import { plainLines } from './markdownPlain.ts'

/** A note's display title: its own title, else the first content line as plain
 * text (the same rule as the desktop Notes list). */
export function noteDisplayTitle(note: { title: string; content: string }): string {
  return note.title.trim() || (plainLines(note.content)[0] ?? '')
}

/** A one-paragraph plain preview of a note body (Markdown markers dropped). */
export function notePreview(content: string, max = 160): string {
  return clip(plainLines(content).join(' '), max)
}

/** The list preview of a note: its body, minus the first plain line when that
 * line already serves as the title. */
export function noteListPreview(note: { title: string; content: string }, max = 160): string {
  const lines = plainLines(note.content)
  return clip((note.title.trim() ? lines : lines.slice(1)).join(' '), max)
}

function clip(flat: string, max: number): string {
  return flat.length > max ? `${flat.slice(0, max - 1)}…` : flat
}
