// Markdown checklists in rendered notes: `- [ ] todo` / `- [x] done` as a read-only
// checkbox in front of the item's text (styled by `.markdown-output` in
// assets/main.css). A small markdown-it rule, no plugin dependency; turned on by
// `useMarkdown({ taskLists: true })` (lib/markdown.ts), so the run view keeps
// rendering `[ ]` as text.
import type MarkdownIt from 'markdown-it'

/** `[ ]`, `[x]` or `[X]` opening a list item, followed by a space or nothing. */
const TASK = /^\[([ xX])\](?:\s+|$)/

export function applyTaskCheckboxes(md: MarkdownIt): void {
  md.core.ruler.after('inline', 'task_checkboxes', (state) => {
    const tokens = state.tokens
    for (let i = 2; i < tokens.length; i++) {
      const inline = tokens[i]
      if (inline.type !== 'inline' || tokens[i - 1].type !== 'paragraph_open') continue
      if (tokens[i - 2].type !== 'list_item_open') continue
      const first = inline.children?.[0]
      if (!first || first.type !== 'text') continue
      const m = TASK.exec(first.content)
      if (!m) continue
      first.content = first.content.slice(m[0].length)
      const box = new state.Token('task_checkbox', 'input', 0)
      box.meta = { checked: m[1] !== ' ' }
      inline.children!.unshift(box)
    }
  })
  md.renderer.rules.task_checkbox = (tokens, idx) =>
    `<input type="checkbox" disabled${tokens[idx].meta?.checked ? ' checked' : ''}>`
}
