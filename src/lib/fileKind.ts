// What the file viewer (components/FileViewer.vue) makes of a path: its kind,
// which renderer shows it, and where a failing renderer falls back to. Pure, no
// '@/' imports, so node --test loads it directly. The renderers themselves are
// registered in components/fileViewer/registry.ts.

export type FileKind = 'text' | 'image' | 'video' | 'audio' | 'pdf' | 'other'

const IMAGE_EXT = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif', 'apng']
const VIDEO_EXT = ['mp4', 'webm', 'mov', 'm4v', 'ogv', 'mkv']
const AUDIO_EXT = ['mp3', 'wav', 'ogg', 'oga', 'flac', 'm4a', 'aac']
/** SQLite databases: the read-only table view (sqlite renderer), never read as text. */
export const SQLITE_EXT = ['db', 'sqlite', 'sqlite3']
const OTHER_EXT = [
  'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'pages', 'numbers', 'key',
  'zip', 'tar', 'gz', 'tgz', 'bz2', 'xz', 'rar', '7z',
  'exe', 'dmg', 'pkg', 'app', 'msi', 'deb', 'bin', 'so', 'dylib', 'dll', 'o', 'a', 'class', 'jar', 'wasm',
  'ttf', 'otf', 'woff', 'woff2', 'eot', 'psd', 'ai', 'sketch', 'fig', 'xcf', 'heic', 'tiff', 'tif', 'raw',
  ...SQLITE_EXT,
]

function extOf(path: string): string {
  const base = (path.split('/').pop() ?? path).toLowerCase()
  return base.includes('.') ? base.slice(base.lastIndexOf('.') + 1) : ''
}

/**
 * `other` files macOS Quick Look renders (`qlmanage -t`): same list and order as
 * QUICKLOOK_EXT in src-tauri/src/commands/files_quicklook.rs.
 */
export const QUICKLOOK_EXT = [
  'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'pages', 'numbers', 'key', 'heic',
  'tiff', 'tif', 'psd', 'ai', 'sketch',
]
export const QUICKLOOK_FEATURE = 'files.quicklook'

/** Quick Look previews exist on macOS only, and only with the switch on. */
export function quickLookOn(os: string, switchOn: boolean): boolean {
  return os === 'macos' && switchOn
}

/** Image size asked of Quick Look: a few fixed sizes, so the cache is hit more. */
export function quickLookPx(cssWidth: number, dpr: number): number {
  const want = cssWidth * dpr
  return [512, 1024, 2048].find((px) => px >= want) ?? 2048
}

export function classify(path: string): FileKind {
  const ext = extOf(path)
  if (IMAGE_EXT.includes(ext)) return 'image'
  if (VIDEO_EXT.includes(ext)) return 'video'
  if (AUDIO_EXT.includes(ext)) return 'audio'
  if (ext === 'pdf') return 'pdf'
  if (OTHER_EXT.includes(ext)) return 'other'
  return 'text'
}

/** Text files that also offer a rendered view. */
export type TextFlavor = 'markdown' | 'html' | 'csv'

export function textFlavor(path: string): TextFlavor | null {
  if (/\.(md|markdown|mdx)$/i.test(path)) return 'markdown'
  if (/\.(html?|xhtml)$/i.test(path)) return 'html'
  if (/\.(csv|tsv)$/i.test(path)) return 'csv'
  return null
}

/** Markdown, HTML and CSV open rendered unless a line was asked for. */
export function opensInPreview(path: string): boolean {
  return textFlavor(path) !== null
}

export const RENDERER_IDS = ['code', 'markdown', 'html', 'csv', 'image', 'video', 'audio', 'pdf', 'fallback', 'too-large', 'large-text', 'quicklook', 'sqlite'] as const
export type RendererId = (typeof RENDERER_IDS)[number]

/** The renderer a kind is read for: decides whether the viewer reads the text. */
export function primaryRenderer(kind: FileKind): RendererId {
  if (kind === 'text') return 'code'
  if (kind === 'other') return 'fallback'
  return kind
}

/** Text files up to this size open in the large-text view; larger ones show the "too large" screen. */
export const LARGE_TEXT_MAX_BYTES = 2 ** 30

export interface ViewState {
  kind: FileKind
  /** The path the backend resolved: its flavor decides the rendered view. */
  path: string
  mode: 'code' | 'preview'
  truncated: boolean
  /** The whole file's size in bytes (from the text read). */
  size: number
  editing: boolean
  /** Quick Look is available (macOS, switch on): `quickLookOn`. */
  quickLook: boolean
  /** The file starts with the SQLite header (sniffed after its text read failed). */
  sqliteMagic: boolean
}

export function rendererFor(s: ViewState): RendererId {
  if (s.kind === 'other' && s.quickLook && QUICKLOOK_EXT.includes(extOf(s.path))) return 'quicklook'
  if (s.kind === 'other' && (s.sqliteMagic || SQLITE_EXT.includes(extOf(s.path)))) return 'sqlite'
  if (s.kind !== 'text') return primaryRenderer(s.kind)
  const flavor = textFlavor(s.path)
  const preview = s.mode === 'preview'
  // The HTML preview renders the file from disk, so it shows even when the text was too large.
  if (flavor === 'html' && preview) return 'html'
  // Past the 2 MiB read: paged from disk up to 1 GiB.
  if (s.truncated) return s.size <= LARGE_TEXT_MAX_BYTES ? 'large-text' : 'too-large'
  // The editor is a textarea over the raw source, inside the code renderer.
  if (s.editing) return 'code'
  if (flavor === 'csv' && preview) return 'csv'
  if (flavor === 'markdown' && preview) return 'markdown'
  return 'code'
}

const NEXT: Record<RendererId, RendererId | null> = {
  markdown: 'code',
  html: 'code',
  csv: 'code',
  code: 'fallback',
  image: 'fallback',
  video: 'fallback',
  audio: 'fallback',
  pdf: 'fallback',
  'too-large': 'fallback',
  'large-text': 'too-large',
  quicklook: 'fallback',
  sqlite: 'fallback',
  fallback: null,
}

/** Where a renderer that failed (threw, or its chunk did not load) falls back to. */
export function nextRenderer(id: RendererId): RendererId | null {
  return NEXT[id]
}

/** `id`, or the first renderer down its chain that has not failed; null when none is left. */
export function resolveRenderer(id: RendererId, failed: ReadonlySet<RendererId>): RendererId | null {
  let cur: RendererId | null = id
  while (cur && failed.has(cur)) cur = nextRenderer(cur)
  return cur
}
