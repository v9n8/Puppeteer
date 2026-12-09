// Styling of markdown while it is typed (components/notes/MarkdownField): the syntax
// tree of the text (`@codemirror/lang-markdown`'s parser) mapped onto CSS classes,
// one mark per styled node. Headings grow, strong / emphasis / code look like what
// they render to, the markers themselves (`#`, `**`, `` ` ``, `>`, `-`) are muted.
// Kept free of CodeMirror imports so `node --test` can load it.

/** Node name (Lezer markdown) → class of MarkdownField's editor theme. */
const MARK_CLASS: Record<string, string> = {
  ATXHeading1: 'cm-md-h1',
  SetextHeading1: 'cm-md-h1',
  ATXHeading2: 'cm-md-h2',
  SetextHeading2: 'cm-md-h2',
  ATXHeading3: 'cm-md-h3',
  ATXHeading4: 'cm-md-h4',
  ATXHeading5: 'cm-md-h4',
  ATXHeading6: 'cm-md-h4',
  StrongEmphasis: 'cm-md-strong',
  Emphasis: 'cm-md-em',
  Strikethrough: 'cm-md-strike',
  InlineCode: 'cm-md-code',
  FencedCode: 'cm-md-code',
  CodeBlock: 'cm-md-code',
  Blockquote: 'cm-md-quote',
  Link: 'cm-md-link',
  HeaderMark: 'cm-md-mark',
  EmphasisMark: 'cm-md-mark',
  StrikethroughMark: 'cm-md-mark',
  CodeMark: 'cm-md-mark',
  CodeInfo: 'cm-md-mark',
  QuoteMark: 'cm-md-mark',
  ListMark: 'cm-md-mark',
  TaskMarker: 'cm-md-mark',
  LinkMark: 'cm-md-mark',
  URL: 'cm-md-mark',
}

export function markClassFor(nodeName: string): string | null {
  return MARK_CLASS[nodeName] ?? null
}

export interface MarkRange {
  from: number
  to: number
  cls: string
}

/** Every styled, non-empty node of the tree, in document order (outer before inner). */
export function collectMarks(tree: {
  iterate(spec: { enter(n: { name: string; from: number; to: number }): void }): void
}): MarkRange[] {
  const out: MarkRange[] = []
  tree.iterate({
    enter(n) {
      const cls = markClassFor(n.name)
      if (cls && n.to > n.from) out.push({ from: n.from, to: n.to, cls })
    },
  })
  return out
}
