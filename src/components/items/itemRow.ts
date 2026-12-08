// The Notes window's sidebar row, built from a note.
import { firstLine } from '@/lib/itemText'
import type { Note } from '@/stores/notes'

export interface ItemRow {
  id: string
  /** '' falls back to "Untitled" when rendered. */
  title: string
  /** The body's first prose line after the title. */
  preview: string
  projectId: string | null
  linkedRunCount: number
  /** ISO time of the age shown (the last edit). */
  at: string
  /** Lower-cased text the search box matches. */
  hay: string
}

export function noteRow(n: Note): ItemRow {
  const ownTitle = n.title.trim()
  const lines = n.content.split('\n').map(firstLine).filter(Boolean)
  return {
    id: n.id,
    title: ownTitle || lines[0] || '',
    // With the title taken from the body, its first line is not repeated.
    preview: (ownTitle ? lines : lines.slice(1)).join(' '),
    projectId: n.project_id,
    linkedRunCount: n.linked_run_count,
    at: n.updated_at,
    hay: `${n.title}\n${n.content}`.toLowerCase(),
  }
}
