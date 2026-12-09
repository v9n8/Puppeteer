<script setup lang="ts">
// The one content field of a note form (notes/NoteEditorForm, QuickCaptureForm): the
// markdown rendered while the field rests, the raw text in a CodeMirror editor while
// it is typed in — the same box. Clicking the rendered text (or tabbing into it)
// starts typing; leaving the field renders it again; a link in the rendered text
// opens (composables/useNoteLinks) instead.
//
// While typing, the text is styled from its syntax tree (lib/markdownMarks):
// headings larger, bold / italic / code as they render, markers muted, colours from
// the app's tokens (light and dark). There is no `@codemirror/language` to resolve,
// so the tree is parsed again on each change — notes are short.
//
// ⌘/Ctrl+Enter emits `submit`, Esc emits `cancel` (not the Esc that ends an IME
// composition); both keys are taken, so the form around sees them handled.
// `sensitive` (secret notes): no spellcheck / autocorrect, and the rendered text
// skips the markdown cache.
import { nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { EditorState, Prec, Transaction } from '@codemirror/state'
import {
  Decoration,
  EditorView,
  ViewPlugin,
  keymap,
  placeholder as cmPlaceholder,
  type DecorationSet,
  type ViewUpdate,
} from '@codemirror/view'
import { defaultKeymap, history, historyKeymap } from '@codemirror/commands'
import { markdown, markdownLanguage } from '@codemirror/lang-markdown'
import { useMarkdown } from '@/lib/markdown'
import { collectMarks } from '@/lib/markdownMarks'
import { useNoteLinks } from '@/composables/useNoteLinks'

const props = withDefaults(
  defineProps<{
    modelValue: string
    placeholder: string
    sensitive?: boolean
    autofocus?: boolean
    /** CSS min-height of the box. */
    minHeight?: string
    /** Relative file links resolve against this project. */
    projectId?: string | null
  }>(),
  { sensitive: false, autofocus: false, minHeight: '10rem', projectId: null },
)

const emit = defineEmits<{
  'update:modelValue': [value: string]
  submit: []
  cancel: []
}>()

const { renderText, loadMarkdown } = useMarkdown({ taskLists: true })
const { openLink } = useNoteLinks(() => props.projectId)

const hostEl = ref<HTMLDivElement | null>(null)
const editing = ref(false)
let view: EditorView | null = null

const markCache = new Map<string, Decoration>()
function marksOf(text: string): DecorationSet {
  const ranges = collectMarks(markdownLanguage.parser.parse(text)).map((m) => {
    let deco = markCache.get(m.cls)
    if (!deco) markCache.set(m.cls, (deco = Decoration.mark({ class: m.cls })))
    return deco.range(m.from, m.to)
  })
  return Decoration.set(ranges, true)
}

const markdownMarks = ViewPlugin.fromClass(
  class {
    decorations: DecorationSet
    constructor(v: EditorView) {
      this.decorations = marksOf(v.state.doc.toString())
    }
    update(u: ViewUpdate) {
      if (u.docChanged) this.decorations = marksOf(u.state.doc.toString())
    }
  },
  { decorations: (p) => p.decorations },
)

const keys = Prec.highest(
  keymap.of([
    { key: 'Mod-Enter', run: () => (emit('submit'), true) },
    { key: 'Escape', run: (v) => !v.composing && (emit('cancel'), true) },
  ]),
)

const theme = EditorView.theme({
  '&': { fontSize: 'calc(13px * var(--text-scale, 1))', color: 'hsl(var(--foreground))' },
  '&.cm-focused': { outline: 'none' },
  '.cm-scroller': { fontFamily: 'var(--font-mono)', lineHeight: '1.6' },
  '.cm-content': { padding: '8px 0', caretColor: 'hsl(var(--foreground))' },
  '.cm-line': { padding: '0 12px' },
  '.cm-placeholder': { color: 'hsl(var(--muted-foreground))' },
  '.cm-md-h1': { fontSize: '1.4em', fontWeight: '700' },
  '.cm-md-h2': { fontSize: '1.25em', fontWeight: '700' },
  '.cm-md-h3': { fontSize: '1.1em', fontWeight: '600' },
  '.cm-md-h4': { fontWeight: '600' },
  '.cm-md-strong': { fontWeight: '700' },
  '.cm-md-em': { fontStyle: 'italic' },
  '.cm-md-strike': { textDecoration: 'line-through' },
  '.cm-md-code': { backgroundColor: 'hsl(var(--muted))', borderRadius: '3px' },
  '.cm-md-quote': { color: 'hsl(var(--muted-foreground))' },
  '.cm-md-link': { color: 'hsl(var(--primary))' },
  '.cm-md-mark': { color: 'hsl(var(--muted-foreground))', opacity: '0.75' },
})

/** Show the editor and put the caret at the end of the text. */
function startEditing() {
  editing.value = true
  void nextTick(() => {
    if (!view) return
    view.requestMeasure()
    view.focus()
    view.dispatch({ selection: { anchor: view.state.doc.length } })
  })
}

/** A click in the rendered text: a link opens, anywhere else starts typing. */
function onRenderedClick(e: MouseEvent) {
  if (!openLink(e)) startEditing()
}

onMounted(() => {
  void loadMarkdown()
  view = new EditorView({
    parent: hostEl.value!,
    state: EditorState.create({
      doc: props.modelValue,
      extensions: [
        keys,
        history(),
        keymap.of([...defaultKeymap, ...historyKeymap]),
        markdown({ base: markdownLanguage }),
        markdownMarks,
        EditorView.lineWrapping,
        cmPlaceholder(props.placeholder),
        theme,
        EditorView.contentAttributes.of(
          props.sensitive ? { spellcheck: 'false', autocorrect: 'off', autocapitalize: 'off' } : {},
        ),
        EditorView.updateListener.of((u) => {
          if (u.docChanged) emit('update:modelValue', u.state.doc.toString())
        }),
        EditorView.domEventHandlers({
          // Switching to another app keeps the editor; leaving the field renders it.
          blur: () => {
            if (document.hasFocus()) editing.value = false
          },
        }),
      ],
    }),
  })
  if (props.autofocus) startEditing()
})

onBeforeUnmount(() => view?.destroy())

// A draft put back from outside (a restored secret draft, a cleared form). Kept out of the
// undo history, so ⌘Z right after it does not empty the field or bring back the old text.
watch(
  () => props.modelValue,
  (text) => {
    if (view && text !== view.state.doc.toString()) {
      view.dispatch({
        changes: { from: 0, to: view.state.doc.length, insert: text },
        annotations: Transaction.addToHistory.of(false),
      })
    }
  },
)

defineExpose({ focus: startEditing })
</script>

<template>
  <div
    class="flex flex-col rounded-md border bg-card transition-colors"
    :class="editing ? 'border-primary ring-2 ring-primary/20' : 'border-input hover:border-foreground/60'"
    :style="{ minHeight }"
  >
    <!-- A click under the last line still lands in the editor. -->
    <div v-show="editing" ref="hostEl" class="flex-1 cursor-text" @mousedown.self.prevent="startEditing" />
    <!-- v-if: hidden, the text is not rendered again on every keystroke. -->
    <div
      v-if="!editing"
      class="flex-1 cursor-text px-3 py-2"
      tabindex="0"
      role="textbox"
      aria-multiline="true"
      :aria-label="placeholder"
      @mousedown.prevent
      @focus="startEditing"
      @click="onRenderedClick"
    >
      <div
        v-if="modelValue.trim()"
        class="markdown-output text-sm"
        v-html="renderText(modelValue, sensitive)"
      />
      <p v-else class="text-sm text-muted-foreground">{{ placeholder }}</p>
    </div>
  </div>
</template>
