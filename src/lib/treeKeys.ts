// Keyboard model of the file tree, after the WAI-ARIA tree pattern: the rows the
// user can see, which row is the single Tab stop, and what a key does on a row.
// Pure (no Vue / DOM) so every key is unit-tested; FileTree applies the result.

/** One visible row of the flattened tree. `level` starts at 1 (aria-level). */
export type TreeRow = { id: string; level: number; isDir: boolean; expanded: boolean; parentId: string | null }

export type TreeAction = { kind: 'focus' | 'expand' | 'collapse' | 'open' | 'toggle' | 'menu'; id: string } | null

type TreeKey = Pick<KeyboardEvent, 'key' | 'shiftKey' | 'altKey' | 'ctrlKey' | 'metaKey'>
type TreeEntry = { path: string; is_dir: boolean }

/**
 * Rows in display order: depth-first from the root (`''`), descending only into
 * expanded folders. A folder still loading has no children yet, so no child rows.
 */
export function visibleRows(
  children: Readonly<Record<string, readonly TreeEntry[]>>,
  expanded: ReadonlySet<string>,
): TreeRow[] {
  const rows: TreeRow[] = []
  const walk = (dir: string, level: number, parentId: string | null) => {
    for (const entry of children[dir] ?? []) {
      const open = entry.is_dir && expanded.has(entry.path)
      rows.push({ id: entry.path, level, isDir: entry.is_dir, expanded: open, parentId })
      if (open) walk(entry.path, level + 1, entry.path)
    }
  }
  walk('', 1, null)
  return rows
}

/** The row that carries `tabindex="0"`: focused row, else active file, else first row. */
export function rovingId(
  rows: readonly TreeRow[],
  focusedId: string | null,
  activeId: string | null | undefined,
): string | null {
  for (const id of [focusedId, activeId]) {
    if (id != null && rows.some((r) => r.id === id)) return id
  }
  return rows[0]?.id ?? null
}

/**
 * What `key` does on row `currentId`, or null when the tree leaves the key alone.
 * Keys held with Cmd / Ctrl / Alt are app shortcuts on every OS, so the tree never
 * takes them. Shift+F10 stands in for the Menu key, which Mac keyboards lack.
 */
export function treeKeyAction(rows: readonly TreeRow[], currentId: string | null, key: TreeKey): TreeAction {
  if (rows.length === 0 || key.ctrlKey || key.metaKey || key.altKey) return null
  const first = rows[0].id
  const last = rows[rows.length - 1].id
  if (key.key === 'Home') return { kind: 'focus', id: first }
  if (key.key === 'End') return { kind: 'focus', id: last }
  const at = rows.findIndex((r) => r.id === currentId)
  if (at === -1) {
    if (key.key === 'ArrowDown') return { kind: 'focus', id: first }
    if (key.key === 'ArrowUp') return { kind: 'focus', id: last }
    return null
  }
  const row = rows[at]
  switch (key.key) {
    case 'ArrowDown':
      return at + 1 < rows.length ? { kind: 'focus', id: rows[at + 1].id } : null
    case 'ArrowUp':
      return at > 0 ? { kind: 'focus', id: rows[at - 1].id } : null
    case 'ArrowRight': {
      if (!row.isDir) return null
      if (!row.expanded) return { kind: 'expand', id: row.id }
      const next = rows[at + 1]
      return next?.parentId === row.id ? { kind: 'focus', id: next.id } : null
    }
    case 'ArrowLeft':
      if (row.isDir && row.expanded) return { kind: 'collapse', id: row.id }
      return row.parentId !== null ? { kind: 'focus', id: row.parentId } : null
    case 'Enter':
      return { kind: row.isDir ? 'toggle' : 'open', id: row.id }
    case 'ContextMenu':
      return { kind: 'menu', id: row.id }
    case 'F10':
      return key.shiftKey ? { kind: 'menu', id: row.id } : null
    default:
      return null
  }
}
