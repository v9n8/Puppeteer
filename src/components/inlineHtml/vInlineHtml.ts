// Render buttons for the ```html blocks of an answer (wrapped in `.html-fence`
// by lib/htmlFence). A desktop part of the run log (streamLogDesktopParts.ts):
// the phone controller never loads it.
//
// The button is plain DOM, like the copy button (lib/copyCode.ts), because it
// goes into v-html output; it is left out while the answer still streams. Its
// click mounts InlineHtmlPreview under the block, with the app's context (i18n).
// v-html throws the DOM away on change without telling Vue, so on every update
// the previews whose container left the host are unmounted, and all of them
// when the host goes.

import { h, render, type AppContext, type Directive, type DirectiveBinding } from 'vue'
import { i18n } from '@/i18n/core'
import { isOverInlineHtmlLimit, mountSet, type MountSet } from '@/lib/htmlFence'
import type { InlineHtmlBinding } from '../streamLogDesktop'
import InlineHtmlPreview from './InlineHtmlPreview.vue'

const hosts = new WeakMap<HTMLElement, MountSet<HTMLElement>>()

function mountsOf(host: HTMLElement): MountSet<HTMLElement> {
  let mounts = hosts.get(host)
  if (!mounts) {
    mounts = mountSet((container: HTMLElement) => render(null, container))
    hosts.set(host, mounts)
  }
  return mounts
}

function showPreview(fence: HTMLElement, button: HTMLButtonElement, runId: string, appContext: AppContext | null, mounts: MountSet<HTMLElement>) {
  // The text of the code block is the fence's content, unescaped.
  const source = fence.querySelector('pre code')?.textContent ?? ''
  if (isOverInlineHtmlLimit(source)) {
    const note = document.createElement('span')
    note.className = 'html-fence-note'
    note.textContent = i18n.global.t('streamLog.inlineHtml.tooLarge')
    button.replaceWith(note)
    return
  }
  button.hidden = true
  const container = document.createElement('div')
  fence.appendChild(container)
  mounts.add(container)
  const hide = () => {
    mounts.drop(container)
    container.remove()
    button.hidden = false
  }
  const vnode = h(InlineHtmlPreview, { runId, source, onHide: hide })
  vnode.appContext = appContext
  render(vnode, container)
}

function decorate(host: HTMLElement, binding: DirectiveBinding<InlineHtmlBinding>) {
  const mounts = mountsOf(host)
  mounts.sweep((container) => host.contains(container))
  const runId = binding.value?.runId
  if (!runId || binding.value?.live) return
  const appContext = binding.instance?.$.appContext ?? null
  host.querySelectorAll<HTMLElement>('.html-fence').forEach((fence) => {
    if (fence.dataset.inlineHtmlDecorated) return
    fence.dataset.inlineHtmlDecorated = '1'
    const bar = document.createElement('div')
    bar.className = 'html-fence-bar'
    const button = document.createElement('button')
    button.type = 'button'
    button.className = 'html-fence-render-btn'
    // Read `t` at decoration, like the copy button: the language can change.
    button.textContent = i18n.global.t('streamLog.inlineHtml.render')
    button.addEventListener('click', (e) => {
      // Not the markdown container's prose handler.
      e.preventDefault()
      e.stopPropagation()
      showPreview(fence, button, runId, appContext, mounts)
    })
    bar.appendChild(button)
    fence.appendChild(bar)
  })
}

export const vInlineHtml: Directive<HTMLElement, InlineHtmlBinding> = {
  mounted: decorate,
  updated: decorate,
  beforeUnmount: (host) => {
    hosts.get(host)?.clear()
    hosts.delete(host)
  },
}
