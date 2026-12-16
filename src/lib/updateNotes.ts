// The notes of the offered release, as the update dialog shows them (tested in
// __tests__/updateNotes.test.mjs). They come from the release manifest, so they
// are untrusted: read defensively, rendered as text only, and the release link
// is built from the version only when it parses as semver.
import { compareVersions, type ChangeKind, type ReleaseNote } from './whatsNew.ts'
import type { UpdateNotes } from './updateStatus.ts'

/** Same cap as the backend's (commands/updates/notes.rs). */
export const MAX_NOTE_ITEMS = 50

const KIND_ORDER: ChangeKind[] = ['added', 'improved', 'changed', 'fixed']

const REPO_RELEASES = 'https://github.com/v9n8/Puppeteer/releases/tag'

/** The notes of a state payload, or null when absent or not the expected shape (the dialog then links to the release page). */
export function notesView(raw: unknown): UpdateNotes | null {
  if (typeof raw !== 'object' || raw === null) return null
  const { date, items } = raw as { date?: unknown; items?: unknown }
  if (typeof date !== 'string' || !Array.isArray(items) || items.length === 0 || items.length > MAX_NOTE_ITEMS) return null
  const out: ReleaseNote[] = []
  for (const item of items) {
    if (typeof item !== 'object' || item === null) return null
    const { kind, en, vi } = item as Record<string, unknown>
    if (typeof kind !== 'string' || !KIND_ORDER.includes(kind as ChangeKind)) return null
    if (typeof en !== 'string' || typeof vi !== 'string') return null
    out.push({ kind: kind as ChangeKind, en, vi })
  }
  return { date, items: out }
}

/** Added, Improved, Changed, Fixed, as the What's new card orders them; the order inside a kind is the manifest's. */
export function sortedNotes(notes: UpdateNotes): ReleaseNote[] {
  return KIND_ORDER.flatMap((kind) => notes.items.filter((i) => i.kind === kind))
}

/** The GitHub Release page of `version`, or null when it is not a version. */
export function releaseUrl(version: string): string | null {
  if (compareVersions(version, version) === null) return null
  return `${REPO_RELEASES}/v${version.trim()}`
}
