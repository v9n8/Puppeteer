<script lang="ts">
// Rendered markdown preview (local markdown-it instance, mirrors RunView), with
// Mermaid diagrams, copy-code buttons, clickable file links and the Contents
// column.
import type MarkdownIt from 'markdown-it'
import { applyMermaidFence } from '@/lib/mermaid'
import { dropRemoteMediaAttr, guardMarkdownImages } from '@/lib/markdownImages'
import { PREVIEW_PURIFY_CONFIG, applyTableAlign, dropPreviewClassAttr } from '@/lib/markdownSanitize'
import type { FileViewerContext } from '../context'

interface MarkdownEngine { md: MarkdownIt; sanitize: (html: string) => string }

// One engine per viewer (as before the split), kept across this renderer's
// remounts (Preview ↔ Raw) so switching back never shows the unrendered text.
const engines = new WeakMap<FileViewerContext, Promise<MarkdownEngine | null>>()
const ready = new WeakMap<FileViewerContext, MarkdownEngine>()

async function loadMarkdown(): Promise<MarkdownEngine | null> {
  try {
    const [MarkdownIt, DOMPurify] = await Promise.all([
      import('markdown-it').then(m => m.default),
      import('dompurify').then(m => m.default),
    ])
    const _md = new MarkdownIt({ html: true, linkify: true, typographer: true, breaks: true })
    applyMermaidFence(_md)
    applyTableAlign(_md)
    guardMarkdownImages(_md)
    // Raw HTML can still carry <img src=https:…>, srcset or SVG <image href>.
    // A private instance keeps the hook off the shared DOMPurify (Slack uses it).
    const purify = DOMPurify(window)
    purify.addHook('uponSanitizeAttribute', dropRemoteMediaAttr)
    purify.addHook('uponSanitizeAttribute', dropPreviewClassAttr)
    return { md: _md, sanitize: (html: string) => purify.sanitize(html, PREVIEW_PURIFY_CONFIG) }
  } catch {
    /* no engine; renderText falls back to escaped text */
    return null
  }
}
</script>

<script setup lang="ts">
import { computed, ref, shallowRef } from 'vue'
import MarkdownOutline from '@/components/files/MarkdownOutline.vue'
import OutlineToggle from '@/components/files/OutlineToggle.vue'
import { hasHeadings } from '@/lib/markdownOutline'
import { useUILayoutStore } from '@/stores/uiLayout'
import { useRunsStore } from '@/stores/runs'
import { vMermaid } from '@/lib/mermaid'
import { vCopyCode } from '@/lib/copyCode'
import { matchProjectFile, hrefFileRef, linkTargetPath, decorateFileLinks } from '@/lib/fileLinks'
import { useFileViewer } from '../context'

const ctx = useFileViewer()
const { projectPath, path, content, fontSize, projectFileSet, viewerBodyEl, openFile, openUrl } = ctx
const runsStore = useRunsStore()
const uiLayout = useUILayoutStore()

const engine = shallowRef<MarkdownEngine | null>(ready.get(ctx) ?? null)
if (!engine.value) {
  if (!engines.has(ctx)) engines.set(ctx, loadMarkdown())
  void engines.get(ctx)!.then((e) => {
    if (!e) return
    ready.set(ctx, e)
    engine.value = e
  })
}

function escapeHtml(s: string): string {
  return s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')
}
function renderText(md: string): string {
  const e = engine.value
  if (!e) return escapeHtml(md ?? '').replace(/\n/g, '<br/>')
  // html:true lets raw HTML through (needed for inline <svg> diagrams in docs),
  // so sanitize before v-html: no <script>, event handlers, styles or classes
  // other than the mermaid placeholder (lib/markdownSanitize.ts) — the app's
  // CSP is only a backup.
  return e.sanitize(e.md.render(md ?? ''))
}

const vFileLinks = {
  mounted: (el: HTMLElement) => decorateFileLinks(el, (raw) => matchProjectFile(raw, projectFileSet.value)),
  updated: (el: HTMLElement) => decorateFileLinks(el, (raw) => matchProjectFile(raw, projectFileSet.value)),
}
function onProseClick(e: MouseEvent) {
  const target = e.target as HTMLElement
  const code = target.closest('code.file-link') as HTMLElement | null
  const fp = code?.getAttribute('data-file-path')
  if (fp) { e.preventDefault(); openFile(fp, null); return }
  const anchor = target.closest('a') as HTMLAnchorElement | null
  if (anchor) {
    e.preventDefault()
    const href = anchor.getAttribute('href') ?? ''
    if (!href) return
    if (/^(https?:|mailto:)/i.test(href)) { openUrl(href); return }
    const ref = hrefFileRef(href)
    if (!ref) return
    // A relative link is read from this file's folder first, so `b.md` in
    // `docs/a.md` opens `docs/b.md`, not another `b.md` the suffix match finds.
    const local = linkTargetPath(path.value, ref.path)
    const file = projectFileSet.value.has(local) ? local : matchProjectFile(ref.path, projectFileSet.value, projectPath.value)
    if (file) { openFile(file, ref.line); return }
    // Not in the project list (git-ignored, outside the project, created since
    // the list loaded): open it only when it is a real file.
    if (!projectPath.value) return
    runsStore.statPaths(projectPath.value, [local]).then(
      ([ok]) => { if (ok) openFile(local, ref.line) },
      () => { /* backend unavailable: the link stays inert */ },
    )
  }
}

const mdEl = ref<HTMLElement | null>(null)
// Shown only for a markdown preview outside editing, so headings are all it needs.
const hasOutline = computed(() => hasHeadings(content.value))
</script>

<template>
  <div class="flex items-start min-h-full">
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
</template>
