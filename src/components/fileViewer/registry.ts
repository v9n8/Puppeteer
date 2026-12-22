// The file viewer's renderers, one lazy chunk each. `needsContent`: the shell
// reads the file's text for it (the others get the asset URL / path only).
// A new renderer adds its id in lib/fileKind.ts (with its fallback link) and
// its entry here.
import { defineAsyncComponent, type Component } from 'vue'
import type { RendererId } from '@/lib/fileKind'

export interface RendererEntry {
  component: Component
  needsContent: boolean
}

export const RENDERERS: Record<RendererId, RendererEntry> = {
  code: { component: defineAsyncComponent(() => import('./renderers/CodeRenderer.vue')), needsContent: true },
  markdown: { component: defineAsyncComponent(() => import('./renderers/MarkdownRenderer.vue')), needsContent: true },
  html: { component: defineAsyncComponent(() => import('./renderers/HtmlRenderer.vue')), needsContent: true },
  csv: { component: defineAsyncComponent(() => import('./renderers/CsvRenderer.vue')), needsContent: true },
  image: { component: defineAsyncComponent(() => import('./renderers/ImageRenderer.vue')), needsContent: false },
  video: { component: defineAsyncComponent(() => import('./renderers/VideoRenderer.vue')), needsContent: false },
  audio: { component: defineAsyncComponent(() => import('./renderers/AudioRenderer.vue')), needsContent: false },
  pdf: { component: defineAsyncComponent(() => import('./renderers/PdfRenderer.vue')), needsContent: false },
  fallback: { component: defineAsyncComponent(() => import('./renderers/FallbackRenderer.vue')), needsContent: false },
  'too-large': { component: defineAsyncComponent(() => import('./renderers/TooLargeRenderer.vue')), needsContent: false },
  'large-text': { component: defineAsyncComponent(() => import('./renderers/LargeTextRenderer.vue')), needsContent: false },
  quicklook: { component: defineAsyncComponent(() => import('./renderers/QuickLookRenderer.vue')), needsContent: false },
  sqlite: { component: defineAsyncComponent(() => import('./renderers/SqliteRenderer.vue')), needsContent: false },
}
