// Stands in for src/views/FileViewerWindow.vue in errorBoundaryPopoutRuntime:
// a pop-out view whose render throws (an odd file the viewer cannot draw).
import { defineComponent } from 'vue'

export default defineComponent({
  name: 'FileViewerWindow',
  setup() {
    return () => {
      throw new Error('fixture file viewer render failed')
    }
  },
})
