// What FileViewer.vue (the shell) shares with its renderers. A renderer has no
// props and no emits: it reads the open file's state and writes the few things
// it owns through this context, so adding a renderer never widens the shell.
import { inject, provide, type InjectionKey, type Ref } from 'vue'
import type { ZoomPan } from './useZoomPan'

export interface FileViewerContext {
  projectPath: Readonly<Ref<string>>
  /** The path the host asked for: relative links resolve from it. */
  path: Readonly<Ref<string>>
  /** The path the backend resolved. */
  curPath: Readonly<Ref<string>>
  absPath: Readonly<Ref<string>>
  /** Media / PDF / HTML-preview URL; a new one on every (re)load and after an HTML save. */
  assetUrl: Readonly<Ref<string>>
  content: Readonly<Ref<string>>
  curLine: Readonly<Ref<number | null>>
  mode: Readonly<Ref<'code' | 'preview'>>
  fontSize: Readonly<Ref<number>>
  /** +1 per file opened (not per reload): renderers drop per-file state on it. */
  loadSeq: Readonly<Ref<number>>
  projectFileSet: Readonly<Ref<Set<string>>>
  /** The scroll container around every renderer (outline, find). */
  viewerBodyEl: Readonly<Ref<HTMLElement | null>>
  zoom: ZoomPan
  editing: Readonly<Ref<boolean>>
  editContent: Ref<string>
  saveError: Readonly<Ref<string | null>>
  /** The raw view's rows root, set by the code renderer: Quote reads the selected lines from it. */
  codeEl: Ref<HTMLElement | null>
  /** A line to scroll to once the rows are shown; the code renderer clears it. */
  scrollLine: Ref<number | null>
  openFile: (path: string, line: number | null) => void
  openUrl: (url: string) => void
  openInApp: () => void
  revealInFolder: () => void
  openInVscode: () => void
}

const FILE_VIEWER: InjectionKey<FileViewerContext> = Symbol('fileViewer')

export function provideFileViewer(ctx: FileViewerContext): void {
  provide(FILE_VIEWER, ctx)
}

export function useFileViewer(): FileViewerContext {
  const ctx = inject(FILE_VIEWER, null)
  if (!ctx) throw new Error('useFileViewer() outside FileViewer')
  return ctx
}
