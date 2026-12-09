// A previewed .md file is untrusted (cloned repo, Slack attachment), and its
// raw HTML lands in the app's own document. A `<style>` or `<link>` sheet, a
// `style=""` or a utility `class=""` (Tailwind is global) could hide or fake
// app UI, so the preview strips them. Only the mermaid placeholder classes
// survive: the mermaid directive finds its blocks by them, and raw HTML using
// those names does no more than a ```mermaid fence already does.
// Table column alignment travels as the plain `align` attribute instead
// (applyTableAlign), so markdown-it's own `style="text-align:…"` is not lost.
import type { UponSanitizeAttributeHookEvent } from 'dompurify'
import type MarkdownIt from 'markdown-it'

export const PREVIEW_CLASS_ALLOW: readonly string[] = Object.freeze([
  'mermaid-diagram',
  'mermaid-render',
  'mermaid-src',
])

// FORBID_TAGS matches any namespace, so SVG <style> goes too.
export const PREVIEW_PURIFY_CONFIG = Object.freeze({
  USE_PROFILES: { html: true, svg: true, svgFilters: true },
  FORBID_TAGS: ['style', 'link'],
  FORBID_ATTR: ['style'],
})

/** DOMPurify `uponSanitizeAttribute` hook: keep `class` only when every token is a mermaid placeholder. */
export function dropPreviewClassAttr(_node: Element, data: UponSanitizeAttributeHookEvent): void {
  if (data.attrName.toLowerCase() !== 'class') return
  const tokens = data.attrValue.split(/\s+/).filter(Boolean)
  if (!tokens.length || !tokens.every((c) => PREVIEW_CLASS_ALLOW.includes(c))) data.keepAttr = false
}

const TABLE_ALIGN = /^text-align:(left|center|right)$/

/**
 * markdown-it core rule: turn the table cells' `style="text-align:x"` into
 * `align="x"` (left / center / right only), since the preview forbids `style`.
 */
export function applyTableAlign(md: MarkdownIt): void {
  md.core.ruler.push('table_align', (state) => {
    for (const token of state.tokens) {
      if (token.type !== 'th_open' && token.type !== 'td_open') continue
      const style = token.attrGet('style')
      if (style === null) continue
      token.attrs = (token.attrs ?? []).filter(([name]) => name !== 'style')
      const align = TABLE_ALIGN.exec(style)?.[1]
      if (align) token.attrSet('align', align)
    }
  })
}
