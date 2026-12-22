// Stands in for fileViewer/renderers/MarkdownRenderer.vue in
// fileViewerFallbackRuntime: a renderer whose render function throws (an odd
// file it cannot draw). Counts its attempts in `globalThis.__markdownRenders`.
import { defineComponent } from 'vue'

export default defineComponent({
  name: 'MarkdownRenderer',
  setup() {
    return () => {
      globalThis.__markdownRenders = (globalThis.__markdownRenders ?? 0) + 1
      throw new Error('fixture markdown render failed')
    }
  },
})
