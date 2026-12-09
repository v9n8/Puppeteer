<script setup lang="ts">
// Self-contained file viewer: loads a project file and renders it (syntax-
// highlighted text, rendered/raw markdown or HTML, images, video, audio, PDF, or an
// "open externally" fallback). Used in a file tab of the Session area
// (sessions/FileTabView) and in the file's own window (FileViewerWindow). Hosts
// add buttons (new window, pin, back to main) via the #actions slot.
import { ref, computed, watch, onMounted, onUnmounted, nextTick } from 'vue'
import { useI18n } from 'vue-i18n'
import {
  FileCode2, AArrowDown, AArrowUp, ExternalLink, FileQuestion, FileWarning, FolderOpen, Code2, Pencil, Save, X, Search, ZoomIn, ZoomOut, Columns2,
} from 'lucide-vue-next'
import { convertFileSrc } from '@tauri-apps/api/core'
import * as pdfjsLib from 'pdfjs-dist'
import PdfWorkerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url'
pdfjsLib.GlobalWorkerOptions.workerSrc = PdfWorkerUrl
import { openPath, revealItemInDir } from '@tauri-apps/plugin-opener'
import type MarkdownIt from 'markdown-it'
import { Button, SegmentedControl } from '@/components/ui'
import ViewerFileName from '@/components/files/ViewerFileName.vue'
import ViewerReloadButton from '@/components/files/ViewerReloadButton.vue'
import { useDiskChange } from '@/composables/useDiskChange'
import { useSelectionSurface } from '@/composables/useSelectionSurface'
import type { QuoteSource } from '@/lib/quote'
import { isImeKey } from '@/lib/imeKey'
import { usePageFind } from '@/composables/usePageFind'
import FindBar from '@/components/FindBar.vue'
import CompareFilePicker from '@/components/files/CompareFilePicker.vue'
import MarkdownOutline from '@/components/files/MarkdownOutline.vue'
import OutlineToggle from '@/components/files/OutlineToggle.vue'
import TextCompareView from '@/components/files/TextCompareView.vue'
import { useFileCompare } from '@/composables/useFileCompare'
import { useSaveShortcut } from '@/composables/useSaveShortcut'
import { hasHeadings } from '@/lib/markdownOutline'
import { useUILayoutStore } from '@/stores/uiLayout'
import { useRunsStore } from '@/stores/runs'
import { useProjectsStore } from '@/stores/projects'
import { applyMermaidFence, vMermaid } from '@/lib/mermaid'
import { dropRemoteMediaAttr, guardMarkdownImages } from '@/lib/markdownImages'
import { PREVIEW_PURIFY_CONFIG, applyTableAlign, dropPreviewClassAttr } from '@/lib/markdownSanitize'
import { vCopyCode } from '@/lib/copyCode'
import { matchProjectFile, hrefFileRef, isAbsolute, linkTargetPath, decorateFileLinks } from '@/lib/fileLinks'
import { loadFontPrefs } from '@/lib/appFonts'

const props = withDefaults(defineProps<{
  projectPath: string
  path: string
  line?: number | null
  /** Enables the "Compare" button on images (only where a compare host exists,
   *  i.e. the main window — not the bare pop-out viewer). */
  canCompare?: boolean
  /** Where Quote sends a selection (a session the host picked); null = no Quote. */
  quoteTarget?: { label: string; append: (text: string, source: QuoteSource, note?: string) => void } | null
}>(), {
  line: null,
  canCompare: false,
  quoteTarget: null,
})

const emit = defineEmits<{
  /** A file link inside the markdown preview was clicked. */
  'open-file': [path: string, line: number | null]
  /** An http(s)/mailto link inside the markdown preview was clicked. */
  'open-url': [url: string]
  /** Unsaved edits appeared / are gone (the host asks before closing the tab). */
  dirty: [value: boolean]
}>()

const { t } = useI18n()
const runsStore = useRunsStore()
const projectsStore = useProjectsStore()

// ── File-type classification ──────────────────────────────────────────────
type FileKind = 'text' | 'image' | 'video' | 'audio' | 'pdf' | 'other'
const IMAGE_EXT = ['png', 'jpg', 'jpeg', 'gif', 'webp', 'svg', 'bmp', 'ico', 'avif', 'apng']
const VIDEO_EXT = ['mp4', 'webm', 'mov', 'm4v', 'ogv', 'mkv']
const AUDIO_EXT = ['mp3', 'wav', 'ogg', 'oga', 'flac', 'm4a', 'aac']
const OTHER_EXT = [
  'doc', 'docx', 'xls', 'xlsx', 'ppt', 'pptx', 'odt', 'ods', 'odp', 'rtf', 'pages', 'numbers', 'key',
  'zip', 'tar', 'gz', 'tgz', 'bz2', 'xz', 'rar', '7z',
  'exe', 'dmg', 'pkg', 'app', 'msi', 'deb', 'bin', 'so', 'dylib', 'dll', 'o', 'a', 'class', 'jar', 'wasm',
  'ttf', 'otf', 'woff', 'woff2', 'eot', 'psd', 'ai', 'sketch', 'fig', 'xcf', 'heic', 'tiff', 'tif', 'raw',
]
function extOf(path: string): string {
  const base = (path.split('/').pop() ?? path).toLowerCase()
  return base.includes('.') ? base.slice(base.lastIndexOf('.') + 1) : ''
}
function fileKind(path: string): FileKind {
  const ext = extOf(path)
  if (IMAGE_EXT.includes(ext)) return 'image'
  if (VIDEO_EXT.includes(ext)) return 'video'
  if (AUDIO_EXT.includes(ext)) return 'audio'
  if (ext === 'pdf') return 'pdf'
  if (OTHER_EXT.includes(ext)) return 'other'
  return 'text'
}

// ── Viewer state ──────────────────────────────────────────────────────────
const curPath = ref('')
const curLine = ref<number | null>(null)
const content = ref('')
const truncated = ref(false)
const loading = ref(false)
const error = ref<string | null>(null)
const reloading = ref(false)
const kind = ref<FileKind>('text')
const { changedOnDisk, clearDiskChange } = useDiskChange(() => (fileKind(props.path) === 'text' ? props : null), { content, truncated, loading, reloading, error })
const assetUrl = ref('')
const absPath = ref('')
const bodyEl = ref<HTMLElement | null>(null)

// ── Image zoom / pan ─────────────────────────────────────────────────────────
// The image preview supports zooming (buttons or Ctrl/Cmd + wheel) and dragging
// to pan when zoomed in. State resets whenever a new file loads.
const ZOOM_MIN = 0.1
const ZOOM_MAX = 8
const zoom = ref(1)
const panX = ref(0)
const panY = ref(0)
const panning = ref(false)
let panStartX = 0
let panStartY = 0
let panOriginX = 0
let panOriginY = 0

// Zoom resizes the <img> layout box (fit size × zoom) instead of using CSS
// scale(): scale() stretches the bitmap rasterized at fit size (blurry when
// zoomed, SVGs never re-rasterize), while a real box makes the browser resample
// from the source at every level. No permanent transform / will-change either:
// a GPU layer makes WebKit downsample large images with low quality, so the
// fit-to-view preview looks blurry. Pan uses translate only while non-zero.
const IMAGE_PAD = 16 // matches the container's p-4
const imageBoxEl = ref<HTMLElement | null>(null)
const imageNatural = ref<{ w: number; h: number } | null>(null)
const imageBoxWidth = ref(0)
const viewportHeight = ref(window.innerHeight)

// Largest size that fits the box without upscaling (like max-w/max-h-full).
const imageFit = computed(() => {
  const n = imageNatural.value
  if (!n || !imageBoxWidth.value) return null
  const availW = Math.max(1, imageBoxWidth.value - IMAGE_PAD * 2)
  const availH = Math.max(1, viewportHeight.value * 0.85 - IMAGE_PAD * 2)
  const s = Math.min(1, availW / n.w, availH / n.h)
  return { w: n.w * s, h: n.h * s }
})

// The box keeps its fit height while zoomed so the page layout doesn't jump.
const imageBoxStyle = computed(() =>
  imageFit.value ? { height: `${Math.max(200, imageFit.value.h + IMAGE_PAD * 2)}px` } : {},
)

const imageTransform = computed(() => {
  const fit = imageFit.value
  const panned = panX.value !== 0 || panY.value !== 0
  return {
    // Until the natural size is known, fall back to CSS fit.
    ...(fit
      ? { width: `${fit.w * zoom.value}px`, height: `${fit.h * zoom.value}px`, maxWidth: 'none', maxHeight: 'none' }
      : { maxWidth: '100%', maxHeight: '100%' }),
    transform: panned ? `translate(${panX.value}px, ${panY.value}px)` : 'none',
    willChange: panning.value ? 'transform' : 'auto',
    cursor: zoom.value > 1 ? (panning.value ? 'grabbing' : 'grab') : 'default',
  }
})

function onImageLoad(e: Event) {
  const img = e.target as HTMLImageElement
  // SVGs without intrinsic size report 0 — keep the CSS fit fallback for them.
  imageNatural.value = img.naturalWidth && img.naturalHeight
    ? { w: img.naturalWidth, h: img.naturalHeight }
    : null
}

let imageBoxObserver: ResizeObserver | null = null
watch(imageBoxEl, (el) => {
  imageBoxObserver?.disconnect()
  imageBoxObserver = null
  if (!el) return
  imageBoxWidth.value = el.clientWidth
  imageBoxObserver = new ResizeObserver(() => { imageBoxWidth.value = el.clientWidth })
  imageBoxObserver.observe(el)
})
function onWindowResize() { viewportHeight.value = window.innerHeight }

// ── PDF (pdf.js → canvas) ────────────────────────────────────────────────────
// PDFs render page-by-page into <canvas> elements so the app owns the zoom: the
// current `zoom` becomes pdf.js's render scale, giving sharp output at any level
// (unlike scaling a raster snapshot). Re-rendering is serialised so a zoom change
// mid-render restarts cleanly instead of drawing to a canvas already in use.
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
    const task = pdfjsLib.getDocument({ data: new Uint8Array(buf) })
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
    pdfError.value = String(e)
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
  const textLayer = new pdfjsLib.TextLayer({ textContentSource, container, viewport })
  await textLayer.render()
}

function resetZoom() {
  zoom.value = 1
  panX.value = 0
  panY.value = 0
}

function clampZoom(v: number): number {
  return Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, v))
}

function setZoom(next: number) {
  const z = clampZoom(next)
  if (z === zoom.value) return
  // Recenter pan when zooming back to fit so the image doesn't drift off-screen.
  if (z <= 1) { panX.value = 0; panY.value = 0 }
  zoom.value = z
}

function zoomIn() { setZoom(zoom.value * 1.25) }
function zoomOut() { setZoom(zoom.value / 1.25) }

// Zoom keeping the image point under (clientX, clientY) fixed on screen. The
// image is centred in its box, offset by the pan.
function zoomAt(next: number, clientX: number, clientY: number) {
  const box = imageBoxEl.value
  const prev = zoom.value
  setZoom(next)
  if (!box || zoom.value === prev || zoom.value <= 1) return
  const r = box.getBoundingClientRect()
  const px = clientX - (r.left + r.width / 2)
  const py = clientY - (r.top + r.height / 2)
  const k = zoom.value / prev
  panX.value = px - (px - panX.value) * k
  panY.value = py - (py - panY.value) * k
}

function onImageWheel(e: WheelEvent) {
  if (!(e.ctrlKey || e.metaKey)) return
  e.preventDefault()
  zoomAt(zoom.value * (e.deltaY < 0 ? 1.1 : 1 / 1.1), e.clientX, e.clientY)
}

function onImageDblClick(e: MouseEvent) {
  if (zoom.value > 1) resetZoom()
  else zoomAt(2, e.clientX, e.clientY)
}

function onPanStart(e: PointerEvent) {
  if (zoom.value <= 1 || e.button !== 0) return
  e.preventDefault()
  panning.value = true
  panStartX = e.clientX
  panStartY = e.clientY
  panOriginX = panX.value
  panOriginY = panY.value
  ;(e.currentTarget as HTMLElement).setPointerCapture?.(e.pointerId)
}

function onPanMove(e: PointerEvent) {
  if (!panning.value) return
  panX.value = panOriginX + (e.clientX - panStartX)
  panY.value = panOriginY + (e.clientY - panStartY)
}

function onPanEnd(e: PointerEvent) {
  if (!panning.value) return
  panning.value = false
  ;(e.currentTarget as HTMLElement).releasePointerCapture?.(e.pointerId)
}

// Scroll container of the preview and raw views; the selection toolbar is scoped to it.
const viewerBodyEl = ref<HTMLElement | null>(null)

const lines = computed(() => content.value.split('\n'))
// Gutter grows with the digit count so 5+ digit line numbers at large font sizes never spill
// into the code; 1.25rem is the gutter's pl-2 + pr-3.
const gutterWidth = computed(() => `calc(${Math.max(String(lines.value.length).length, 2)}ch + 1.25rem)`)
const isMarkdown = computed(() => /\.(md|markdown|mdx)$/i.test(curPath.value))
const isHtml = computed(() => /\.(html?|xhtml)$/i.test(curPath.value))
const isCsv = computed(() => /\.(csv|tsv)$/i.test(curPath.value))
// Markdown, HTML and CSV are text files that also offer a rendered view.
const previewable = computed(() => isMarkdown.value || isHtml.value || isCsv.value)

// ── CSV / TSV parsing ───────────────────────────────────────────────────────
// A small RFC 4180-style parser: it honours quoted fields (which may contain the
// delimiter, quotes escaped as "", and embedded newlines) so the rendered table
// matches what a spreadsheet would show. TSV files use a tab delimiter.
function parseDelimited(text: string, delimiter: string): string[][] {
  const rows: string[][] = []
  let row: string[] = []
  let field = ''
  let inQuotes = false
  let started = false
  const pushField = () => { row.push(field); field = '' }
  const pushRow = () => { pushField(); rows.push(row); row = []; started = false }
  for (let i = 0; i < text.length; i++) {
    const c = text[i]
    started = true
    if (inQuotes) {
      if (c === '"') {
        if (text[i + 1] === '"') { field += '"'; i++ }
        else inQuotes = false
      } else field += c
      continue
    }
    if (c === '"') inQuotes = true
    else if (c === delimiter) pushField()
    else if (c === '\n') pushRow()
    else if (c === '\r') { /* swallow CR, handled by the following LF */ }
    else field += c
  }
  // Flush the trailing field/row unless the file ends on a clean newline.
  if (started || field.length || row.length) pushRow()
  return rows
}

const csvRows = computed<string[][]>(() => {
  if (!isCsv.value || !content.value) return []
  const delimiter = /\.tsv$/i.test(curPath.value) ? '\t' : ','
  return parseDelimited(content.value, delimiter)
})
const csvColumnCount = computed(() =>
  csvRows.value.reduce((max, r) => Math.max(max, r.length), 0),
)
const mode = ref<'code' | 'preview'>('code')
// The HTML preview is an iframe: out of reach of font size, search and selection.
const htmlPreview = computed(() => isHtml.value && mode.value === 'preview')

// ── Inline editing (text / markdown only) ───────────────────────────────────
// Only plain-text/markdown files that loaded fully (not truncated, no error)
// may be edited in place. Media, binaries and oversized files stay read-only.
const editing = ref(false)
const editContent = ref('')
const saving = ref(false)
const saveError = ref<string | null>(null)
const editable = computed(() =>
  kind.value === 'text' && !truncated.value && !error.value && !loading.value,
)
const dirty = computed(() => editing.value && editContent.value !== content.value)
watch(dirty, (v) => emit('dirty', v))

function startEdit() {
  if (!editable.value) return
  editContent.value = content.value
  saveError.value = null
  editing.value = true
  // Markdown / HTML edits happen against the raw source, not the rendered preview.
  if (previewable.value) mode.value = 'code'
}

function cancelEdit() {
  editing.value = false
  saveError.value = null
}

async function saveEdit() {
  if (saving.value || !editable.value) return
  saving.value = true
  saveError.value = null
  try {
    await runsStore.writeProjectFile(props.projectPath, curPath.value, editContent.value)
    content.value = editContent.value
    clearDiskChange()
    editing.value = false
    // The preview renders the file on disk, so it must re-fetch after a save.
    if (isHtml.value) assetUrl.value = pageUrl(absPath.value)
  } catch (e) {
    saveError.value = String(e)
  } finally {
    saving.value = false
  }
}

// Adjustable font size (px) for text / markdown.
const fontSize = ref(loadFontPrefs().appSize)
const FONT_MIN = 10
const FONT_MAX = 28
function bumpFontSize(delta: number) {
  fontSize.value = Math.max(FONT_MIN, Math.min(FONT_MAX, fontSize.value + delta))
}

// ── Markdown rendering (local instance, mirrors RunView) ────────────────────
const mdReady = ref(false)
let _md: MarkdownIt | null = null
let _sanitize: ((html: string) => string) | null = null
function escapeHtml(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}
function renderText(md: string): string {
  if (!mdReady.value || !_md) return escapeHtml(md ?? '').replace(/\n/g, '<br/>')
  const html = _md.render(md ?? '')
  // html:true lets raw HTML through (needed for inline <svg> diagrams in docs),
  // so sanitize before v-html: no <script>, event handlers, styles or classes
  // other than the mermaid placeholder (lib/markdownSanitize.ts) — the app's
  // CSP is only a backup.
  return _sanitize ? _sanitize(html) : html
}
async function loadMarkdown() {
  if (_md) return
  try {
    const [MarkdownIt, DOMPurify] = await Promise.all([
      import('markdown-it').then(m => m.default),
      import('dompurify').then(m => m.default),
    ])
    _md = new MarkdownIt({ html: true, linkify: true, typographer: true, breaks: true })
    applyMermaidFence(_md)
    applyTableAlign(_md)
    guardMarkdownImages(_md)
    // Raw HTML can still carry <img src=https:…>, srcset or SVG <image href>.
    // A private instance keeps the hook off the shared DOMPurify (Slack uses it).
    const purify = DOMPurify(window)
    purify.addHook('uponSanitizeAttribute', dropRemoteMediaAttr)
    purify.addHook('uponSanitizeAttribute', dropPreviewClassAttr)
    _sanitize = (html: string) => purify.sanitize(html, PREVIEW_PURIFY_CONFIG)
    mdReady.value = true
  } catch {
    /* leave _md null; renderText falls back to escaped text */
  }
}

// ── Project file index (for clickable file links in markdown preview) ───────
const projectFileSet = ref<Set<string>>(new Set())
async function loadProjectFiles() {
  if (!props.projectPath) return
  try {
    const entries = await runsStore.listProjectFiles(props.projectPath)
    projectFileSet.value = new Set(entries.filter(e => !e.is_dir).map(e => e.path))
  } catch {
    projectFileSet.value = new Set()
  }
}
const vFileLinks = {
  mounted: (el: HTMLElement) => decorateFileLinks(el, (raw) => matchProjectFile(raw, projectFileSet.value)),
  updated: (el: HTMLElement) => decorateFileLinks(el, (raw) => matchProjectFile(raw, projectFileSet.value)),
}
function onProseClick(e: MouseEvent) {
  const target = e.target as HTMLElement
  const code = target.closest('code.file-link') as HTMLElement | null
  const fp = code?.getAttribute('data-file-path')
  if (fp) { e.preventDefault(); emit('open-file', fp, null); return }
  const anchor = target.closest('a') as HTMLAnchorElement | null
  if (anchor) {
    e.preventDefault()
    const href = anchor.getAttribute('href') ?? ''
    if (!href) return
    if (/^(https?:|mailto:)/i.test(href)) { emit('open-url', href); return }
    const ref = hrefFileRef(href)
    if (!ref) return
    // A relative link is read from this file's folder first, so `b.md` in
    // `docs/a.md` opens `docs/b.md`, not another `b.md` the suffix match finds.
    const local = linkTargetPath(props.path, ref.path)
    const path = projectFileSet.value.has(local) ? local : matchProjectFile(ref.path, projectFileSet.value, props.projectPath)
    if (path) { emit('open-file', path, ref.line); return }
    // Not in the project list (git-ignored, outside the project, created since
    // the list loaded): open it only when it is a real file.
    if (!props.projectPath) return
    runsStore.statPaths(props.projectPath, [local]).then(
      ([ok]) => { if (ok) emit('open-file', local, ref.line) },
      () => { /* backend unavailable: the link stays inert */ },
    )
  }
}

// ── Syntax highlighting (shiki) for the raw text view ───────────────────────
type HlToken = { content: string; color?: string }
const highlightedLines = ref<HlToken[][] | null>(null)
const MAX_HIGHLIGHT_BYTES = 200_000
const LANG_BY_EXT: Record<string, string> = {
  ts: 'typescript', tsx: 'tsx', mts: 'typescript', cts: 'typescript',
  js: 'javascript', jsx: 'jsx', mjs: 'javascript', cjs: 'javascript',
  vue: 'vue', svelte: 'svelte',
  rs: 'rust', go: 'go', py: 'python', rb: 'ruby', php: 'php',
  java: 'java', kt: 'kotlin', kts: 'kotlin', swift: 'swift', scala: 'scala',
  c: 'c', h: 'c', cpp: 'cpp', cc: 'cpp', cxx: 'cpp', hpp: 'cpp', hh: 'cpp',
  cs: 'csharp', m: 'objective-c', mm: 'objective-cpp',
  json: 'json', jsonc: 'jsonc', json5: 'json5',
  yaml: 'yaml', yml: 'yaml', toml: 'toml', ini: 'ini',
  xml: 'xml', html: 'html', htm: 'html',
  css: 'css', scss: 'scss', sass: 'sass', less: 'less',
  sh: 'bash', bash: 'bash', zsh: 'bash', fish: 'fish',
  sql: 'sql', graphql: 'graphql', gql: 'graphql',
  lua: 'lua', dart: 'dart', r: 'r', pl: 'perl',
  md: 'markdown', markdown: 'markdown', mdx: 'mdx',
  proto: 'proto', diff: 'diff', patch: 'diff',
}
function langFromPath(path: string): string | null {
  const base = (path.split('/').pop() ?? path).toLowerCase()
  if (base === 'dockerfile') return 'docker'
  if (base === 'makefile') return 'make'
  const ext = base.includes('.') ? base.slice(base.lastIndexOf('.') + 1) : ''
  return LANG_BY_EXT[ext] ?? null
}
let highlightSeq = 0
async function refreshHighlight() {
  highlightedLines.value = null
  if (mode.value !== 'code') return
  const code = content.value
  if (!code || code.length > MAX_HIGHLIGHT_BYTES) return
  const lang = langFromPath(curPath.value)
  if (!lang) return
  const seq = ++highlightSeq
  try {
    const { codeToTokens } = await import('shiki')
    const dark = document.documentElement.classList.contains('dark')
    const opts = { lang, theme: dark ? 'github-dark' : 'github-light' } as Parameters<typeof codeToTokens>[1]
    const { tokens } = await codeToTokens(code, opts)
    if (seq === highlightSeq) {
      highlightedLines.value = tokens.map((line) => line.map((t) => ({ content: t.content, color: t.color })))
    }
  } catch {
    /* unsupported language or load failure — fall back to plain text */
  }
}
watch([content, mode], refreshHighlight)

// ── Loading ─────────────────────────────────────────────────────────────────
function scrollToLine() {
  const line = curLine.value
  if (!line) return
  const el = bodyEl.value?.querySelector(`[data-line="${line}"]`) as HTMLElement | null
  el?.scrollIntoView({ block: 'center' })
}

// The asset:// protocol serves media by path, so the WebView caches it by URL
// and would re-show a stale image after the file changes on disk. Append a
// cache-busting query param so every (re)load forces a fresh fetch.
function mediaUrl(abs: string): string {
  return `${convertFileSrc(abs)}?v=${Date.now()}`
}

// HTML previews need their relative sub-resources (stylesheets, scripts, images)
// to resolve, which `convertFileSrc` can't do: it percent-encodes the whole path
// into a single URL segment, so `style.css` next to the file would resolve to the
// asset root. Rebuild the same origin with one encoded segment per path component
// instead — on unix an extra leading slash keeps the decoded path absolute, since
// the asset protocol strips the first `/` before opening the file.
function pageUrl(abs: string): string {
  const { origin } = new URL(convertFileSrc(abs))
  const segments = abs.split(/[\\/]/).filter(Boolean).map(encodeURIComponent)
  const prefix = abs.startsWith('/') ? '//' : '/'
  return `${origin}${prefix}${segments.join('/')}?v=${Date.now()}`
}

async function load() {
  const projPath = props.projectPath
  const path = props.path
  if (!projPath || !path) return
  const abs = isAbsolute(path) ? path : `${projPath}/${path}`
  curPath.value = path
  curLine.value = props.line ?? null
  absPath.value = abs
  // Markdown / HTML / CSV open rendered by default unless a specific line was
  // requested (the line-numbered raw view is what can scroll to it).
  mode.value = /\.(md|markdown|mdx|html?|xhtml|csv|tsv)$/i.test(path) && !props.line ? 'preview' : 'code'
  error.value = null
  content.value = ''
  truncated.value = false
  assetUrl.value = ''
  imageNatural.value = null
  resetZoom()
  editing.value = false
  saveError.value = null
  const k = fileKind(path)
  kind.value = k

  if (k !== 'pdf') destroyPdf()
  if (k !== 'text') {
    if (k !== 'other') assetUrl.value = mediaUrl(abs)
    if (k === 'pdf') loadPdf(assetUrl.value)
    loading.value = false
    return
  }

  // HTML stays a text file (editable, line-numbered raw view) but its preview
  // renders the file itself from disk, so it needs an asset URL too.
  if (isHtml.value) assetUrl.value = pageUrl(abs)

  loading.value = true
  try {
    const res = await runsStore.readProjectFile(projPath, path)
    curPath.value = res.path
    truncated.value = res.truncated
    // Never render a partial view for oversized files — the "too large" notice
    // plus an external-editor button replaces the misleadingly incomplete text.
    content.value = res.truncated ? '' : res.content
    clearDiskChange()
  } catch (e) {
    error.value = String(e)
  } finally {
    loading.value = false
  }
  if (!error.value && curLine.value) {
    await nextTick()
    scrollToLine()
  }
}

function onOpenInApp() {
  if (absPath.value) openPath(absPath.value).catch(() => { /* opener unavailable */ })
}
function onRevealInFolder() {
  if (absPath.value) revealItemInDir(absPath.value).catch(() => { /* opener unavailable */ })
}
function onOpenInVscode() {
  if (absPath.value) projectsStore.openInVscode(absPath.value).catch(() => { /* VS Code unavailable */ })
}

// Re-read the file from disk, preserving the current view mode / font size /
// scroll position (unlike load(), which resets them on a fresh open).
async function reload() {
  const projPath = props.projectPath
  const path = props.path
  if (!projPath || !path || reloading.value) return
  if (kind.value !== 'text') {
    // Re-resolve the asset URL so updated media re-fetches from disk.
    if (kind.value !== 'other') assetUrl.value = mediaUrl(absPath.value)
    if (kind.value === 'pdf') loadPdf(assetUrl.value)
    return
  }
  reloading.value = true
  error.value = null
  editing.value = false
  saveError.value = null
  // Re-point the iframe at a fresh URL so the preview picks up the new content.
  if (isHtml.value) assetUrl.value = pageUrl(absPath.value)
  try {
    const res = await runsStore.readProjectFile(projPath, path)
    curPath.value = res.path
    truncated.value = res.truncated
    content.value = res.truncated ? '' : res.content
    clearDiskChange()
  } catch (e) {
    error.value = String(e)
  } finally {
    reloading.value = false
  }
}

// Selected text in the file body (rendered markdown or raw source) gets the
// shared selection toolbar; Copy MD maps it back onto the file's text, Quote
// sends it to the host's session.
const selectionSurface = useSelectionSurface({
  el: viewerBodyEl,
  allow: { quote: true, translate: true, copyMd: true },
  markdownSource: () => [content.value],
  // Asked when the bar shows, while the selection still exists: the quote
  // names the file and, in the raw source, the lines it spans.
  quoteTarget: () => {
    const target = props.quoteTarget
    if (!target) return null
    const lines = selectedLines()
    const source: QuoteSource = lines ? { path: quotePath(), lines } : { path: quotePath() }
    return {
      label: target.label,
      append: (text: string, _anchor?: unknown, note?: string) => target.append(text, source, note),
    }
  },
})

/** The file's path as the session sees it: relative to the project when inside. */
function quotePath(): string {
  const root = props.projectPath.replace(/\/$/, '')
  return curPath.value.startsWith(`${root}/`) ? curPath.value.slice(root.length + 1) : curPath.value
}

/** Source lines the selection spans in the raw view; undefined elsewhere. */
function selectedLines(): QuoteSource['lines'] {
  const body = bodyEl.value
  const sel = window.getSelection()
  if (!body || !sel || sel.rangeCount === 0) return undefined
  const range = sel.getRangeAt(0)
  const rowOf = (node: Node) =>
    (node instanceof Element ? node : node.parentElement)?.closest<HTMLElement>('[data-line]') ?? null
  const startRow = rowOf(range.startContainer)
  const endRow = rowOf(range.endContainer)
  if (!startRow || !endRow || !body.contains(startRow) || !body.contains(endRow)) return undefined
  const start = Number(startRow.dataset.line)
  let end = Number(endRow.dataset.line)
  // A selection ending at the very start of a row (a triple-click) doesn't take
  // that row: nothing of its code is selected.
  const code = endRow.lastElementChild
  if (end > start && code) {
    const head = document.createRange()
    head.setStart(code, 0)
    head.setEnd(range.endContainer, range.endOffset)
    if (!head.toString()) end -= 1
  }
  return { start, end }
}

// A new file replaces the body content — drop any stale selection UI.
watch(() => [props.projectPath, props.path], () => selectionSurface.dismiss())

// ── In-page search (Cmd/Ctrl+F) ─────────────────────────────────────────────
// Full-document find across the rendered body (markdown preview or raw source).
const find = usePageFind(viewerBodyEl)
const { enabled: searchEnabled, open: searchOpen, openFind: openSearch, closeFind: closeSearch } = find

// Content or view mode changed while search is open — recompute against the new
// DOM (old Range objects point at detached nodes).
watch([content, mode, editing], () => {
  if (!searchOpen.value) return
  // Nothing in the parent document to search once the iframe preview takes over.
  if (htmlPreview.value) { closeSearch(); return }
  find.refresh()
})

// ⌘F comes from App.vue's dispatcher (useFindShortcut); Esc closes from anywhere,
// except the Esc that cancels IME text in the find field.
function onSearchKeydown(e: KeyboardEvent) {
  if (e.key === 'Escape' && searchOpen.value && !isImeKey(e)) {
    e.preventDefault()
    closeSearch()
  }
}

// A new file replaces the body — reset search state.
watch(() => [props.projectPath, props.path], () => {
  find.query.value = ''
  closeSearch()
})

onMounted(() => {
  loadMarkdown()
  loadProjectFiles()
  load()
  window.addEventListener('keydown', onSearchKeydown)
  window.addEventListener('resize', onWindowResize)
})
onUnmounted(() => {
  window.removeEventListener('keydown', onSearchKeydown)
  window.removeEventListener('resize', onWindowResize)
  imageBoxObserver?.disconnect()
  destroyPdf()
})
// Re-render the PDF at the new scale whenever the shared zoom changes.
watch(zoom, () => { if (kind.value === 'pdf' && pdfDoc) scheduleRenderPdf() })
watch(() => [props.projectPath, props.path, props.line], () => {
  loadProjectFiles()
  load()
})

const uiLayout = useUILayoutStore()
const fc = useFileCompare(computed(() => props.projectPath), curPath, editing, () => props.path, loading)
const canSearch = computed(() => !!content.value && !htmlPreview.value && searchEnabled.value)
const mdEl = ref<HTMLElement | null>(null)
const hasOutline = computed(() => isMarkdown.value && mode.value === 'preview' && !editing.value && hasHeadings(content.value))
const { shortcutLabel } = useSaveShortcut(editing, saveEdit, viewerBodyEl)

defineExpose({ onRevealInFolder, onOpenInApp })
</script>

<template>
  <div class="relative flex flex-col h-full min-h-0 bg-card">
    <!-- Toolbar -->
    <div class="sticky top-0 z-10 flex flex-wrap items-center gap-1.5 border-b border-border min-h-11 pl-3.5 pr-2.5 py-1.5 shrink-0">
      <FileCode2 class="h-4 w-4 text-primary shrink-0" />
      <ViewerFileName :project-path="projectPath" :path="curPath" :can-copy="editable" :can-compare-image="canCompare" @compare="fc.openPicker" />
      <!-- Raw / rendered toggle, only meaningful for markdown and HTML files -->
      <SegmentedControl
        v-if="previewable && !editing && !loading && !error && (content || isHtml)"
        v-model="mode"
        :stretch="false"
        :options="[
          { value: 'preview', label: t('files.viewer.preview') },
          { value: 'code', label: t('files.viewer.raw') },
        ]"
      />
      <!-- Font size controls -->
      <div v-if="content && !htmlPreview" class="flex items-center rounded-md border border-border overflow-hidden shrink-0">
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.smallerFont')"
          :aria-label="t('files.viewer.smallerFont')"
          :disabled="fontSize <= FONT_MIN"
          @click="bumpFontSize(-1)"
        >
          <AArrowDown class="h-3.5 w-3.5" />
        </button>
        <span class="px-1.5 text-2xs tabular-nums text-foreground/50 border-x border-border select-none">{{ fontSize }}</span>
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.largerFont')"
          :aria-label="t('files.viewer.largerFont')"
          :disabled="fontSize >= FONT_MAX"
          @click="bumpFontSize(1)"
        >
          <AArrowUp class="h-3.5 w-3.5" />
        </button>
      </div>
      <!-- Zoom controls (images & PDF) — mirrors the font-size group for consistency -->
      <div v-if="kind === 'image' || kind === 'pdf'" class="flex items-center rounded-md border border-border overflow-hidden shrink-0">
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.zoomOut')"
          :aria-label="t('files.viewer.zoomOut')"
          :disabled="zoom <= ZOOM_MIN"
          @click="zoomOut"
        >
          <ZoomOut class="h-3.5 w-3.5" />
        </button>
        <button
          class="px-1.5 h-7 text-2xs tabular-nums text-muted-foreground hover:text-foreground border-x border-border select-none cursor-pointer min-w-[3rem]"
          :title="t('files.viewer.resetZoom')"
          :aria-label="t('files.viewer.resetZoom')"
          @click="resetZoom"
        >{{ Math.round(zoom * 100) }}%</button>
        <button
          class="flex items-center justify-center h-7 w-7 text-muted-foreground hover:text-foreground hover:bg-accent transition-colors cursor-pointer disabled:opacity-40 disabled:cursor-default"
          :title="t('files.viewer.zoomIn')"
          :aria-label="t('files.viewer.zoomIn')"
          :disabled="zoom >= ZOOM_MAX"
          @click="zoomIn"
        >
          <ZoomIn class="h-3.5 w-3.5" />
        </button>
      </div>
      <!-- Compare this image with another, side by side -->
      <Button
        v-if="kind === 'image' && canCompare"
        variant="ghost"
        size="icon-sm"
        :title="t('files.compare.compareButton')"
        :aria-label="t('files.compare.compareButton')"
        @click="fc.openPicker"
      >
        <Columns2 class="h-3.5 w-3.5" />
      </Button>
      <!-- Toggle the in-page search bar -->
      <Button
        v-if="canSearch"
        variant="ghost"
        size="icon-sm"
        class="shrink-0"
        :class="{ 'bg-primary/15 text-primary': searchOpen }"
        :title="t('files.viewer.searchInFile')"
        :aria-label="t('files.viewer.searchInFile')"
        :aria-pressed="searchOpen"
        @click="searchOpen ? closeSearch() : openSearch()"
      >
        <Search class="h-3.5 w-3.5" />
      </Button>
      <!-- Reload the file's latest content from disk -->
      <ViewerReloadButton v-if="kind === 'text'" :changed="changedOnDisk" :dirty="dirty" :reloading="reloading" @reload="reload" />
      <!-- Edit toggle (text / markdown files only) -->
      <Button
        v-if="editable && !editing"
        variant="ghost"
        size="icon-sm"
        class="shrink-0"
        :title="t('files.viewer.editFile')"
        :aria-label="t('files.viewer.editFile')"
        @click="startEdit"
      >
        <Pencil class="h-3.5 w-3.5" />
      </Button>
      <!-- Save / cancel controls while editing -->
      <template v-if="editing">
        <Button
          variant="primary"
          size="xs"
          class="shrink-0"
          :title="t('files.viewer.saveChangesShortcut', { key: shortcutLabel })"
          :disabled="saving || !dirty"
          @click="saveEdit"
        >
          <Save class="h-3 w-3" />
          {{ saving ? t('files.viewer.saving') : t('common.save') }}
        </Button>
        <Button
          variant="ghost"
          size="icon-sm"
          class="shrink-0"
          :title="t('files.viewer.cancelEditing')"
          :aria-label="t('files.viewer.cancelEditing')"
          @click="cancelEdit"
        >
          <X class="h-3.5 w-3.5" />
        </Button>
      </template>
      <div class="h-4 w-px bg-border shrink-0" aria-hidden="true" />
      <!-- Host-supplied chrome controls (full-screen, pop-out, close) -->
      <slot name="actions" />
    </div>

    <!-- Zero-height anchor right under the toolbar, so the floating bars never cover it when it wraps -->
    <div v-if="searchOpen || (fc.pickerOpen.value && fc.kind.value)" class="relative z-20 h-0 shrink-0">
      <FindBar
        v-if="searchOpen"
        :find="find"
        :placeholder="t('files.viewer.searchPlaceholder')"
        class="absolute top-2 right-4"
      />
      <CompareFilePicker v-if="fc.pickerOpen.value && fc.kind.value" :project-path="projectPath" :path="curPath" :kind="fc.kind.value" class="absolute top-2 right-4" @pick="fc.pick" @close="fc.pickerOpen.value = false" />
    </div>
    <!-- Body -->
    <div ref="viewerBodyEl" class="flex-1 overflow-auto min-h-0">
      <TextCompareView v-if="fc.second.value" :project-path="projectPath" :path="curPath" :content="truncated || error ? null : content" :other="fc.second.value" @close="fc.closeCompare" />
      <div v-else-if="loading" class="p-4 text-xs text-muted-foreground">{{ t('common.loading') }}</div>
      <div v-else-if="error" class="p-6 flex flex-col items-center gap-3 text-center">
        <FileQuestion class="h-10 w-10 text-foreground/30" />
        <div>
          <p class="text-sm font-medium text-destructive mb-1">{{ t('files.viewer.couldNotOpen') }}</p>
          <p class="text-xs text-foreground/50 font-mono break-all max-w-md">{{ error }}</p>
        </div>
        <div class="flex gap-2">
          <Button size="sm" @click="onOpenInApp">
            <ExternalLink class="h-3.5 w-3.5" /> {{ t('files.viewer.openInDefaultApp') }}
          </Button>
          <Button size="sm" variant="outline" @click="onRevealInFolder">
            <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
          </Button>
        </div>
      </div>
      <!-- Image -->
      <div
        v-else-if="kind === 'image'"
        ref="imageBoxEl"
        class="relative flex items-center justify-center p-4 bg-foreground/5 min-h-[200px] max-h-[85vh] overflow-hidden select-none"
        :style="imageBoxStyle"
        @wheel="onImageWheel"
      >
        <img
          :src="assetUrl"
          :alt="curPath"
          class="shrink-0 object-contain"
          :class="{ 'transition-transform duration-75': !panning }"
          :style="imageTransform"
          decoding="async"
          draggable="false"
          @load="onImageLoad"
          @pointerdown="onPanStart"
          @pointermove="onPanMove"
          @pointerup="onPanEnd"
          @pointercancel="onPanEnd"
          @dblclick="onImageDblClick"
        />
      </div>
      <!-- Video -->
      <div v-else-if="kind === 'video'" class="flex items-center justify-center bg-black">
        <video :src="assetUrl" controls class="max-w-full max-h-[85vh]" />
      </div>
      <!-- Audio -->
      <div v-else-if="kind === 'audio'" class="p-8 flex items-center justify-center">
        <audio :src="assetUrl" controls class="w-full max-w-lg" />
      </div>
      <!-- PDF (rendered to <canvas> by pdf.js so zoom stays sharp) -->
      <div
        v-else-if="kind === 'pdf'"
        class="w-full h-full min-h-[400px] overflow-auto bg-foreground/5"
        :title="t('files.viewer.pdfPreview')"
      >
        <div v-if="pdfError" class="p-10 flex items-center justify-center text-sm text-destructive">
          {{ pdfError }}
        </div>
        <div v-else-if="pdfLoading" class="p-10 flex items-center justify-center text-sm text-foreground/50">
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
      <!-- Non-previewable (office docs, archives, binaries) -->
      <div v-else-if="kind === 'other'" class="p-10 flex flex-col items-center gap-3 text-center">
        <FileQuestion class="h-12 w-12 text-foreground/30" />
        <div>
          <p class="text-sm font-medium text-foreground/80 mb-1">{{ t('files.viewer.previewNotAvailable') }}</p>
          <p class="text-xs text-foreground/50">{{ t('files.viewer.previewNotAvailableHint') }}</p>
        </div>
        <div class="flex gap-2">
          <Button size="sm" @click="onOpenInApp">
            <ExternalLink class="h-3.5 w-3.5" /> {{ t('files.viewer.openInDefaultApp') }}
          </Button>
          <Button size="sm" variant="outline" @click="onRevealInFolder">
            <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
          </Button>
        </div>
      </div>
      <!-- Rendered HTML preview: an iframe over the real file on disk, so its
           own styles, scripts and relative assets load like in a browser.
           Sandboxed to keep the page out of the app window: no allow-popups (no new
           windows) and no allow-same-origin (the asset scope covers the projects, so
           a page sharing the asset origin could fetch() their files). -->
      <iframe
        v-else-if="htmlPreview"
        :src="assetUrl"
        sandbox="allow-scripts allow-forms allow-modals"
        class="w-full h-full min-h-[400px] bg-white"
        :title="t('files.viewer.htmlPreview')"
      />
      <!-- Oversized text file: refuse to render a partial view, point the user
           at an external editor that can open the whole thing. -->
      <div v-else-if="truncated" class="p-10 flex flex-col items-center gap-3 text-center">
        <FileWarning class="h-12 w-12 text-warning/70" />
        <div>
          <p class="text-sm font-medium text-foreground/80 mb-1">{{ t('files.viewer.tooLarge') }}</p>
          <p class="text-xs text-foreground/50 max-w-md">{{ t('files.viewer.tooLargeHint') }}</p>
        </div>
        <div class="flex gap-2">
          <Button size="sm" @click="onOpenInVscode">
            <Code2 class="h-3.5 w-3.5" /> {{ t('files.viewer.openInVscode') }}
          </Button>
          <Button size="sm" variant="outline" @click="onRevealInFolder">
            <FolderOpen class="h-3.5 w-3.5" /> {{ t('files.viewer.revealInFolder') }}
          </Button>
        </div>
      </div>
      <!-- Inline editor (text / markdown), plain textarea against raw source -->
      <div v-else-if="editing" class="flex flex-col h-full min-h-[70vh]">
        <textarea
          v-model="editContent"
          spellcheck="false"
          class="flex-1 w-full resize-none bg-card text-foreground/90 font-mono px-4 py-2 outline-none leading-relaxed min-h-[60vh]"
          :style="{ fontSize: fontSize + 'px' }"
        />
        <p
          v-if="saveError"
          class="shrink-0 px-4 py-2 text-xs text-destructive border-t border-border bg-destructive/10 break-all"
        >{{ saveError }}</p>
      </div>
      <!-- Rendered CSV / TSV table -->
      <div
        v-else-if="isCsv && mode === 'preview'"
        class="p-4 overflow-auto"
      >
        <p v-if="!csvRows.length" class="text-xs text-foreground/50">
          {{ t('files.viewer.csvEmpty') }}
        </p>
        <table
          v-else
          class="border-collapse font-mono text-foreground/90"
          :style="{ fontSize: fontSize + 'px' }"
        >
          <thead>
            <tr>
              <th
                class="sticky top-0 z-[1] select-none text-right tabular-nums px-2 py-1 border border-border bg-card text-foreground/30"
              ></th>
              <th
                v-for="col in csvColumnCount"
                :key="col"
                class="sticky top-0 z-[1] text-left font-semibold px-3 py-1 border border-border bg-muted/50 text-foreground whitespace-pre"
              >{{ csvRows[0][col - 1] ?? '' }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(r, ri) in csvRows.slice(1)" :key="ri" class="even:bg-muted/20">
              <td
                class="select-none text-right tabular-nums px-2 py-1 border border-border bg-card text-foreground/30"
              >{{ ri + 1 }}</td>
              <td
                v-for="col in csvColumnCount"
                :key="col"
                class="px-3 py-1 border border-border whitespace-pre align-top"
              >{{ r[col - 1] ?? '' }}</td>
            </tr>
          </tbody>
        </table>
      </div>
      <!-- Rendered markdown preview -->
      <div v-else-if="isMarkdown && mode === 'preview'" class="flex items-start min-h-full">
        <MarkdownOutline v-if="uiLayout.fileOutlineOpen && hasOutline" :source="content" :preview-el="mdEl" :scroll-el="viewerBodyEl" />
        <div class="flex-1 min-w-0">
          <OutlineToggle v-if="hasOutline && !uiLayout.fileOutlineOpen" />
          <div
            ref="mdEl"
            v-file-links
            v-mermaid
            v-copy-code
            v-html="renderText(content)"
            class="markdown-output p-4 leading-relaxed text-foreground"
            :style="{ fontSize: fontSize + 'px' }"
            @click="onProseClick"
          />
        </div>
      </div>
      <!-- Raw, line-numbered source -->
      <div
        v-else
        ref="bodyEl"
        class="py-2 leading-relaxed font-mono text-foreground/90"
        :style="{ fontSize: fontSize + 'px' }"
      >
        <div
          v-for="(ln, idx) in lines"
          :key="idx"
          :data-line="idx + 1"
          class="flex min-w-max"
          :class="{ 'bg-primary/15': idx + 1 === curLine }"
        >
          <span
            class="search-skip sticky left-0 select-none text-right tabular-nums shrink-0 pr-3 pl-2 border-r border-border bg-card"
            :style="{ width: gutterWidth }"
            :class="idx + 1 === curLine ? 'text-primary' : 'text-foreground/30'"
          >{{ idx + 1 }}</span>
          <span class="px-3 whitespace-pre flex-1">
            <template v-if="highlightedLines && highlightedLines[idx] && highlightedLines[idx].length">
              <span
                v-for="(t, ti) in highlightedLines[idx]"
                :key="ti"
                :style="t.color ? { color: t.color } : undefined"
              >{{ t.content }}</span>
            </template>
            <template v-else>{{ ln || ' ' }}</template>
          </span>
        </div>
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
