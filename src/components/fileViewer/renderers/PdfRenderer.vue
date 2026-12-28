<script setup lang="ts">
// PDF rendered to <canvas> by pdf.js (usePdf) so zoom stays sharp. pdf.js loads
// with the first PDF shown (lib/pdfjsLoader).
import { onUnmounted, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useFileViewer } from '../context'
import { usePdf } from '../usePdf'

const { t } = useI18n()
const { assetUrl, zoom: zp } = useFileViewer()
const { pdfPageCount, pdfLoading, pdfError, setPdfCanvas, setPdfTextLayer, loadPdf, destroyPdf, rerenderPdf } = usePdf(zp.zoom)

// A new URL is a new file or a reload. Registered before the zoom watcher, so a
// file switch (which also resets the zoom) drops the old document first.
watch(assetUrl, (url) => { if (url) void loadPdf(url) }, { immediate: true })
// Re-render the PDF at the new scale whenever the shared zoom changes.
watch(zp.zoom, rerenderPdf)
onUnmounted(destroyPdf)
</script>

<template>
  <div
    class="w-full h-full min-h-[400px] overflow-auto bg-foreground/5"
    :title="t('files.viewer.pdfPreview')"
  >
    <div v-if="pdfError" class="p-10 flex items-center justify-center text-sm text-destructive">
      {{ pdfError }}
    </div>
    <div v-else-if="pdfLoading" class="p-10 flex items-center justify-center text-sm text-muted-foreground">
      {{ t('files.viewer.loadingPdf') }}
    </div>
    <div v-else class="flex flex-col items-center gap-3 p-4">
      <div
        v-for="n in pdfPageCount"
        :key="n"
        class="pdf-page relative shadow-sm bg-white max-w-none"
      >
        <canvas :ref="(el) => setPdfCanvas(n, el)" class="block" />
        <div :ref="(el) => setPdfTextLayer(n, el)" class="textLayer" />
      </div>
    </div>
  </div>
</template>

<style>
/* pdf.js text overlay. Global (not scoped) because pdf.js builds these <span>s
   itself, so they never carry Vue's scoped-style data attribute. Mirrors the
   essentials of pdfjs-dist/web/pdf_viewer.css: transparent, precisely-placed
   text the user can select, copy and search over the rendered page image. */
.textLayer {
  position: absolute;
  inset: 0;
  overflow: clip;
  opacity: 1;
  line-height: 1;
  text-align: initial;
  text-size-adjust: none;
  forced-color-adjust: none;
  transform-origin: 0 0;
  z-index: 1;
  --min-font-size: 1;
  --text-scale-factor: calc(var(--total-scale-factor) * var(--min-font-size));
  --min-font-size-inv: calc(1 / var(--min-font-size));
}
.textLayer :is(span, br) {
  color: transparent;
  position: absolute;
  white-space: pre;
  cursor: text;
  transform-origin: 0% 0%;
  user-select: text;
}
.textLayer > :not(.markedContent),
.textLayer .markedContent span:not(.markedContent) {
  z-index: 1;
  --font-height: 0;
  font-size: calc(var(--text-scale-factor) * var(--font-height));
  --scale-x: 1;
  --rotate: 0deg;
  transform: rotate(var(--rotate)) scaleX(var(--scale-x)) scale(var(--min-font-size-inv));
}
.textLayer .markedContent {
  display: contents;
}
.textLayer ::selection {
  background: rgba(0, 100, 255, 0.3);
}
</style>
