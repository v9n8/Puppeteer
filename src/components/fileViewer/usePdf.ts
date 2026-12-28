// PDF (pdf.js → canvas) for the PDF renderer. Pages render one by one into
// <canvas> elements so the app owns the zoom: the current `zoom` becomes
// pdf.js's render scale, giving sharp output at any level (unlike scaling a
// raster snapshot). Re-rendering is serialised so a zoom change mid-render
// restarts cleanly instead of drawing to a canvas already in use.
import { nextTick, ref, type Ref } from 'vue'
import { loadPdfjs } from '@/lib/pdfjsLoader'
import { backendErrorText } from '@/lib/backendError'
import { i18n } from '@/i18n'

export function usePdf(zoom: Readonly<Ref<number>>) {
  const pdfPageCount = ref(0)
  const pdfLoading = ref(false)
  const pdfError = ref<string | null>(null)
  let pdfDoc: import('pdfjs-dist').PDFDocumentProxy | null = null
  let pdfLoadingTask: import('pdfjs-dist').PDFDocumentLoadingTask | null = null
  const pdfCanvases = new Map<number, HTMLCanvasElement>()
  // A transparent text layer is overlaid on each page's canvas so the rendered
  // image gains real, selectable text: this is what makes copy, drag-select and
  // the shared in-page find (which walks the DOM text nodes under viewerBodyEl)
  // work on PDFs, matching a browser's built-in viewer.
  const pdfTextLayers = new Map<number, HTMLDivElement>()
  let pdfRendering = false
  let pdfRerenderQueued = false

  function setPdfCanvas(n: number, el: unknown) {
    if (el) pdfCanvases.set(n, el as HTMLCanvasElement)
    else pdfCanvases.delete(n)
  }

  function setPdfTextLayer(n: number, el: unknown) {
    if (el) pdfTextLayers.set(n, el as HTMLDivElement)
    else pdfTextLayers.delete(n)
  }

  function destroyPdf() {
    pdfRerenderQueued = false
    pdfCanvases.clear()
    pdfTextLayers.clear()
    pdfPageCount.value = 0
    pdfError.value = null
    pdfDoc = null
    if (pdfLoadingTask) { pdfLoadingTask.destroy(); pdfLoadingTask = null }
  }

  async function loadPdf(url: string) {
    destroyPdf()
    pdfLoading.value = true
    try {
      // Fetch bytes on the webview thread (where the asset URL already resolves for
      // images/iframes) and hand the data to pdf.js, sidestepping range-request and
      // cross-origin quirks of streaming the URL from the worker.
      const buf = await (await fetch(url)).arrayBuffer()
      const task = (await loadPdfjs()).getDocument({ data: new Uint8Array(buf) })
      pdfLoadingTask = task
      const doc = await task.promise
      pdfDoc = doc
      pdfPageCount.value = doc.numPages
      // Clear the loading state *before* rendering: the <canvas> elements live in
      // the `v-else` branch, so they only mount (and register their refs via
      // setPdfCanvas) once pdfLoading is false. Rendering while still loading would
      // find no canvases and leave every page blank.
      pdfLoading.value = false
      await nextTick()
      await scheduleRenderPdf()
    } catch (e) {
      pdfError.value = backendErrorText(e, i18n.global.t)
      pdfLoading.value = false
    }
  }

  async function scheduleRenderPdf() {
    if (pdfRendering) { pdfRerenderQueued = true; return }
    pdfRendering = true
    try {
      do {
        pdfRerenderQueued = false
        await renderPdf()
      } while (pdfRerenderQueued)
    } finally {
      pdfRendering = false
    }
  }

  async function renderPdf() {
    const doc = pdfDoc
    if (!doc) return
    const dpr = window.devicePixelRatio || 1
    const scale = zoom.value
    for (let n = 1; n <= pdfPageCount.value; n++) {
      if (pdfRerenderQueued || doc !== pdfDoc) return // newer zoom / file — restart
      const canvas = pdfCanvases.get(n)
      if (!canvas) continue
      const page = await doc.getPage(n)
      const viewport = page.getViewport({ scale })
      // Back the canvas with device pixels for crisp text on HiDPI displays, then
      // let CSS size it back down to the logical page dimensions.
      canvas.width = Math.floor(viewport.width * dpr)
      canvas.height = Math.floor(viewport.height * dpr)
      canvas.style.width = `${Math.floor(viewport.width)}px`
      canvas.style.height = `${Math.floor(viewport.height)}px`
      const transform = dpr !== 1 ? [dpr, 0, 0, dpr, 0, 0] : undefined
      await page.render({ canvas, viewport, transform }).promise
      await renderPdfTextLayer(n, page, viewport)
    }
  }

  // Build the selectable text overlay for one page. pdf.js positions each glyph's
  // <span> as a percentage of the unscaled page box and sizes it via the
  // --total-scale-factor CSS variable, so the layer tracks the canvas at any zoom.
  async function renderPdfTextLayer(
    n: number,
    page: import('pdfjs-dist').PDFPageProxy,
    viewport: import('pdfjs-dist').PageViewport,
  ) {
    const container = pdfTextLayers.get(n)
    if (!container) return
    container.replaceChildren()
    container.style.setProperty('--total-scale-factor', String(viewport.scale))
    container.style.setProperty('--scale-round-x', '1px')
    container.style.setProperty('--scale-round-y', '1px')
    const textContentSource = await page.getTextContent()
    if (pdfRerenderQueued) return // a newer zoom / file restarted the render
    const textLayer = new (await loadPdfjs()).TextLayer({ textContentSource, container, viewport })
    await textLayer.render()
  }

  /** Re-render the open document at the current zoom (no-op while none is open). */
  function rerenderPdf() {
    if (pdfDoc) void scheduleRenderPdf()
  }

  return { pdfPageCount, pdfLoading, pdfError, setPdfCanvas, setPdfTextLayer, loadPdf, destroyPdf, rerenderPdf }
}
