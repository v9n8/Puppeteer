// ```html blocks of an agent's answer, which the desktop run log can render on
// click (components/inlineHtml/vInlineHtml.ts). The markdown side only wraps
// the usual code block in `<div class="html-fence">`: no button, no frame and
// no copy of the source, so nothing of the page runs or is written until the
// user asks. Applied by the desktop run log only (`useMarkdown({ htmlFence })`);
// the phone controller keeps the plain code block.
// Kept free of `@/` imports so it can be unit-tested with `node --test`.
import type MarkdownIt from 'markdown-it'

/** Largest page the backend accepts (commands/inline_html.rs), in UTF-8 bytes. */
export const INLINE_HTML_MAX_BYTES = 2 * 1024 * 1024

/** Wrap ```html blocks (first info word, any case); other fences render as before. */
export function applyHtmlFence(md: MarkdownIt): void {
  const previous = md.renderer.rules.fence
  md.renderer.rules.fence = (tokens, idx, options, env, self) => {
    const block = previous ? previous(tokens, idx, options, env, self) : self.renderToken(tokens, idx, options)
    const lang = (tokens[idx].info || '').trim().split(/\s+/)[0].toLowerCase()
    return lang === 'html' ? `<div class="html-fence">${block}</div>` : block
  }
}

/** Checked before the backend call: a page it would refuse is not sent. */
export function isOverInlineHtmlLimit(source: string): boolean {
  return new TextEncoder().encode(source).length > INLINE_HTML_MAX_BYTES
}

const ERROR_KEYS = new Map([
  ['too_large', 'streamLog.inlineHtml.tooLarge'],
  ['invalid_run', 'streamLog.inlineHtml.errors.invalid_run'],
  ['unknown_run', 'streamLog.inlineHtml.errors.unknown_run'],
  ['refused', 'streamLog.inlineHtml.errors.refused'],
  ['write_failed', 'streamLog.inlineHtml.errors.write_failed'],
])

/** The message key for a `write_inline_html` error code; never the raw value. */
export function inlineHtmlErrorKey(err: unknown): string {
  return (typeof err === 'string' && ERROR_KEYS.get(err)) || 'streamLog.inlineHtml.errors.generic'
}

/**
 * The containers previews are mounted into inside one markdown host. Each is
 * unmounted exactly once: on Hide, when v-html replaced the content around it,
 * or when the host goes, so no Vue tree outlives its DOM.
 */
export function mountSet<C>(unmount: (container: C) => void) {
  const live = new Set<C>()
  const sweep = (keep: (container: C) => boolean) => {
    for (const container of [...live]) {
      if (keep(container)) continue
      live.delete(container)
      unmount(container)
    }
  }
  return {
    add: (container: C) => void live.add(container),
    drop: (container: C) => sweep((c) => c !== container),
    sweep,
    clear: () => sweep(() => false),
    size: () => live.size,
  }
}

export type MountSet<C> = ReturnType<typeof mountSet<C>>
