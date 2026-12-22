// Stands in for fileViewer/renderers/FallbackRenderer.vue in
// fileViewerFallbackRuntime: the last renderer of every chain. Fails in setup
// while `globalThis.__fallbackFail` is set; otherwise shows a marker.
import { defineComponent, h } from 'vue'

export default defineComponent({
  name: 'FallbackRenderer',
  setup() {
    if (globalThis.__fallbackFail) throw new Error('fixture fallback setup failed')
    return () => h('p', { id: 'fallback-fixture' }, 'fallback fixture')
  },
})
