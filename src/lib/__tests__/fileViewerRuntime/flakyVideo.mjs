// Stands in for fileViewer/renderers/VideoRenderer.vue in
// fileViewerFallbackRuntime: fails in setup while `globalThis.__videoFail` is
// set (a renderer that stays mounted from one file to the next).
import { defineComponent, h } from 'vue'

export default defineComponent({
  name: 'VideoRenderer',
  setup() {
    if (globalThis.__videoFail) throw new Error('fixture video setup failed')
    return () => h('video', { id: 'video-fixture' })
  },
})
