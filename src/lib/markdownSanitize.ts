// A previewed .md file is untrusted (cloned repo, Slack attachment), and its
// raw HTML lands in the app's own document. A `<style>` or `<link>` sheet, a
// `style=""` or a utility `class=""` (Tailwind is global) could hide or fake
// app UI, so the preview strips them. Only the mermaid placeholder classes
// survive: the mermaid directive finds its blocks by them, and raw HTML using
// those names does no more than a ```mermaid fence already does.
import type { UponSanitizeAttributeHookEvent } from 'dompurify'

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
