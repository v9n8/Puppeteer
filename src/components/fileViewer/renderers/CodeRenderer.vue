<script setup lang="ts">
// Raw, line-numbered source with syntax highlighting (shiki), and the inline
// editor (a plain textarea over the raw source) while editing.
import { computed, onMounted, ref, watch } from 'vue'
import { useFileViewer } from '../context'

const { content, curPath, curLine, mode, fontSize, editing, editContent, saveError, codeEl, scrollLine } = useFileViewer()

const lines = computed(() => content.value.split('\n'))
// Gutter grows with the digit count so 5+ digit line numbers at large font sizes never spill
// into the code; 1.25rem is the gutter's pl-2 + pr-3.
const gutterWidth = computed(() => `calc(${Math.max(String(lines.value.length).length, 2)}ch + 1.25rem)`)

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
void refreshHighlight()
watch([content, mode], refreshHighlight)

// The shell asks for a line after a load; the rows may only now be mounted
// (this renderer loads lazily), so scroll once they are, then clear the request.
function scrollToLine() {
  const line = scrollLine.value
  if (!line) return
  scrollLine.value = null
  const el = codeEl.value?.querySelector(`[data-line="${line}"]`) as HTMLElement | null
  el?.scrollIntoView({ block: 'center' })
}
onMounted(scrollToLine)
watch(scrollLine, scrollToLine, { flush: 'post' })
</script>

<template>
  <!-- Inline editor (text / markdown), plain textarea against raw source -->
  <div v-if="editing" class="flex flex-col h-full min-h-[70vh]">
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
  <!-- Raw, line-numbered source -->
  <div
    v-else
    ref="codeEl"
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
        :class="idx + 1 === curLine ? 'text-primary' : 'text-muted-foreground'"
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
</template>
