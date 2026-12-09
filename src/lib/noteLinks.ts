// Where a link in a note's rendered markdown points (composables/useNoteLinks opens
// it): a web or mail address for the OS, or a file — relative to the note's
// project unless absolute — for the app's file viewer. Links never navigate the
// webview. Kept free of Vue / Tauri imports so `node --test` can load it.

export type NoteLinkTarget = { kind: 'url'; url: string } | { kind: 'file'; path: string }

/** The target of `href`; null when there is nothing to open. */
export function noteLinkTarget(href: string): NoteLinkTarget | null {
  if (!href) return null
  if (/^(https?:|mailto:)/i.test(href)) return { kind: 'url', url: href }
  // A file path: strip any #fragment, decode %-escapes.
  let path = href.replace(/#.*$/, '')
  try {
    path = decodeURIComponent(path)
  } catch {
    /* keep raw on malformed escapes */
  }
  return path ? { kind: 'file', path } : null
}

/** A file path of a link against the project root, unless it is absolute already. */
export function resolveNotePath(path: string, root: string): string {
  return path.startsWith('/') ? path : `${root.replace(/\/$/, '')}/${path}`
}
